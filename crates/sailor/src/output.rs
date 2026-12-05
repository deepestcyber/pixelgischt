//! The output loop: streaming broadsides to the display, round after round.
//!
//! Every connection streams all broadsides, each starting at a different
//! point of the round. So a connection the display refuses costs throughput,
//! but no pixel goes missing ([ADR 8], one connection per host may be all
//! there is).
//!
//! The broadsides come from a [`Fleet`]: when a sprite moves, a connection
//! fires the salvos that came with the change, once, then goes on with the
//! new broadsides at the same share of the round.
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

/// Bytes handed to the socket per write, at most: each write ends on a whole
/// line. Small enough to notice a stop request and new broadsides quickly,
/// large enough that system calls do not dominate.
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
    /// Salvos taken up but not yet fired whole.
    salvos: Vec<Arc<Broadside>>,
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
            salvos: Vec::new(),
        }
    }

    pub fn position(&self) -> Position {
        self.position
    }

    /// Takes up the fleet's current broadsides and the salvos since, if
    /// they changed.
    fn follow(&mut self, fleet: &Fleet) {
        if fleet.generation() == self.generation {
            return;
        }
        let (generation, broadsides, salvos) = fleet.load_since(self.generation);
        self.salvos.extend(salvos);
        self.position = remap(&self.broadsides, &broadsides, self.position);
        self.generation = generation;
        self.broadsides = broadsides;
    }
}

/// Fires the fleet's broadsides at `out` round after round, from where `aim`
/// is, until `stop` is set or a write fails. New broadsides in the fleet are
/// taken up at the next write, after firing their salvos once. `aim` is left
/// where it got to; a salvo cut by a failed write is fired again whole.
pub fn fire(
    out: &mut impl Write,
    fleet: &Fleet,
    aim: &mut Aim,
    stop: &AtomicBool,
) -> io::Result<()> {
    while !stop.load(Ordering::Relaxed) {
        aim.follow(fleet);
        if !aim.salvos.is_empty() {
            for salvo in &aim.salvos {
                out.write_all(salvo.bytes())?;
            }
            aim.salvos.clear();
        }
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
        let mut end = (pos.offset + CHUNK).min(bytes.len());
        // End on a whole line, so that a salvo or new broadsides taken up
        // before the next write do not run into a cut one. A broadside ends
        // with a line break, so its last piece needs no search.
        if end < bytes.len()
            && let Some(newline) = bytes[pos.offset..end].iter().rposition(|&b| b == b'\n')
        {
            end = pos.offset + newline + 1;
        }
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
    use rand::rngs::Xoshiro256PlusPlus;
    use rand::{RngExt, SeedableRng};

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
                fleet.store(broadsides, None);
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
        // Swapped right after the first write.
        sink.swap = Some((&fleet, 1, vec![new.clone()]));
        let mut aim = Aim::new(&fleet, 0, 1);
        let _ = fire(&mut sink, &fleet, &mut aim, &AtomicBool::new(false));
        // Every write ends on a whole line, so what follows a swap, new
        // broadsides or a salvo, never runs into a cut line.
        let lines: Vec<&str> = std::str::from_utf8(&sink.written)
            .unwrap()
            .split_terminator('\n')
            .collect();
        // The last one may be cut by the limit.
        let whole = &lines[..lines.len() - 1];
        let first: Vec<&str> = std::str::from_utf8(old.bytes()).unwrap().lines().collect();
        let switched = whole
            .iter()
            .position(|l| {
                let x: u32 = l.split(' ').nth(1).unwrap().parse().unwrap();
                x >= 500
            })
            .unwrap();
        // The first write: old lines only, whole, at most a chunk.
        assert_eq!(whole[..switched], first[..switched]);
        assert!(whole[..switched].iter().map(|l| l.len() + 1).sum::<usize>() <= CHUNK);
        // Then only the new broadside's lines, all whole.
        for line in &whole[switched..] {
            let f: Vec<&str> = line.split(' ').collect();
            assert_eq!(f.len(), 4, "{line}");
            assert_eq!(f[0], "PX", "{line}");
            let x: u32 = f[1].parse().unwrap();
            assert!((500..600).contains(&x), "{line}");
        }
        // Going on at the same share of the round.
        let rest = whole[switched..].join("\n");
        let resumed = new
            .bytes()
            .windows(64)
            .position(|w| rest.as_bytes().starts_with(w));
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
                fleet.store(vec![line.clone()], None);
            });
            let mut aim = Aim::new(&fleet, 0, 1);
            // Ends when the sink is full.
            let result = fire(&mut sink, &fleet, &mut aim, &AtomicBool::new(false));
            assert!(result.is_err());
        });
        assert!(sink.written.starts_with(line.bytes()));
    }

    #[test]
    fn salvos_are_fired_once_when_taken_up() {
        let sprite = broadside_at(10, 10, 0, 1);
        let fleet = Fleet::new(vec![sprite.clone()]);
        let mut aim = Aim::new(&fleet, 0, 1);
        // Two changes before the connection looks: both salvos count.
        let first = broadside_at(2, 1, 500, 2);
        let second = broadside_at(2, 1, 600, 3);
        fleet.store(vec![sprite.clone()], Some(first.clone()));
        fleet.store(vec![sprite.clone()], Some(second.clone()));
        let round = sprite.bytes().len();
        let mut sink = Sink::new(first.bytes().len() + second.bytes().len() + round * 3);
        let _ = fire(&mut sink, &fleet, &mut aim, &AtomicBool::new(false));
        let salvos = [first.bytes(), second.bytes()].concat();
        assert!(sink.written.starts_with(&salvos));
        // Then only the sprite, round after round: no salvo again.
        let rest = &sink.written[salvos.len()..];
        assert_eq!(&rest[..round], sprite.bytes());
        assert_eq!(&rest[round..round * 2], sprite.bytes());
    }

    #[test]
    fn a_salvo_cut_by_a_failed_write_is_fired_again() {
        let sprite = broadside_at(4, 4, 0, 1);
        let salvo = broadside_at(3, 1, 500, 2);
        let fleet = Fleet::new(vec![sprite.clone()]);
        let mut aim = Aim::new(&fleet, 0, 1);
        fleet.store(vec![sprite.clone()], Some(salvo.clone()));
        let mut cut = Sink::new(10);
        assert!(fire(&mut cut, &fleet, &mut aim, &AtomicBool::new(false)).is_err());
        let mut sink = Sink::new(salvo.bytes().len() + 5);
        let _ = fire(&mut sink, &fleet, &mut aim, &AtomicBool::new(false));
        assert!(sink.written.starts_with(salvo.bytes()));
    }

    /// Whether `line` is `PX <x> <y> <rrggbb>` in the form displays take.
    fn is_valid_line(line: &str) -> bool {
        let fields: Vec<&str> = line.split(' ').collect();
        let decimal = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        let hex =
            |s: &str| s.len() == 6 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        matches!(fields.as_slice(), ["PX", x, y, c] if decimal(x) && decimal(y) && hex(c))
    }

    /// A connection under stress: takes random amounts per write, as TCP may,
    /// swaps new broadsides into the fleet after random numbers of bytes,
    /// with or without a salvo, and fails after `limit` bytes.
    struct Chaos<'a> {
        written: Vec<u8>,
        limit: usize,
        fleet: &'a Fleet,
        pool: &'a [Arc<Broadside>],
        rng: Xoshiro256PlusPlus,
        next_swap: usize,
    }

    impl Write for Chaos<'_> {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let room = self.limit - self.written.len();
            if room == 0 {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            let n = self.rng.random_range(1..=buf.len().min(room));
            self.written.extend_from_slice(&buf[..n]);
            if self.written.len() >= self.next_swap {
                // The first one draws something: with nothing to draw a
                // connection waits, and this one would wait forever.
                let count = self.rng.random_range(0..=2);
                let first = self.pool[self.rng.random_range(0..self.pool.len() - 1)].clone();
                let broadsides = std::iter::once(first)
                    .chain(
                        (0..count)
                            .map(|_| self.pool[self.rng.random_range(0..self.pool.len())].clone()),
                    )
                    .collect();
                let salvo = self
                    .rng
                    .random_bool(0.5)
                    .then(|| self.pool[self.rng.random_range(0..self.pool.len())].clone());
                self.fleet.store(broadsides, salvo);
                self.next_swap = self.written.len() + self.rng.random_range(1..=50_000);
            }
            Ok(n)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn only_whole_valid_lines_reach_the_display_under_swaps_salvos_and_failures() {
        // Sprites of several sizes and places, partly off the display, and
        // an empty one, last.
        let pool: Vec<Arc<Broadside>> = vec![
            broadside_at(1, 1, 0, 1),
            broadside_at(7, 3, 990, 2),
            broadside_at(50, 40, 123, 3),
            broadside_at(200, 150, -20, 4),
            Arc::new(Broadside::new()),
        ];
        for seed in 0..10 {
            let fleet = Fleet::new(vec![pool[2].clone(), pool[3].clone()]);
            let mut rng = Xoshiro256PlusPlus::seed_from_u64(seed);
            let mut aim = Aim::new(&fleet, 0, 1);
            // Several connections in a row, each failing at some point, going
            // on as `run_connection` does.
            for _ in 0..5 {
                let mut out = Chaos {
                    written: Vec::new(),
                    limit: rng.random_range(1..=500_000),
                    fleet: &fleet,
                    pool: &pool,
                    rng: Xoshiro256PlusPlus::seed_from_u64(rng.random()),
                    next_swap: rng.random_range(1..=50_000),
                };
                let result = fire(&mut out, &fleet, &mut aim, &AtomicBool::new(false));
                assert!(result.is_err());
                aim.position = line_start(&aim.broadsides, aim.position);
                let text = std::str::from_utf8(&out.written).unwrap();
                let mut lines: Vec<&str> = text.split('\n').collect();
                // The failure may cut the last line; it is lost with the
                // connection. Everything before is whole and valid.
                lines.pop();
                for line in lines {
                    assert!(is_valid_line(line), "seed {seed}: {line:?}");
                }
            }
        }
    }

    #[test]
    fn valid_lines_are_recognised() {
        assert!(is_valid_line("PX 0 12 00ff9a"));
        for bad in [
            "",
            "PX 1 2",
            "PX 1 2 00FF9A",
            "PX 1 2 00ff9",
            "PX -1 2 000000",
            "PX 1 2 000000 x",
            "PXPX 1 2 000000",
            "PX 12PX 3 4 000000",
        ] {
            assert!(!is_valid_line(bad), "{bad:?}");
        }
    }
}
