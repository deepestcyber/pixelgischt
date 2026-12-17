//! The output loop: streaming broadsides to the display, round after round.
//!
//! Every connection streams all broadsides, each connection starting at a
//! different point of the round. So a connection the display refuses costs
//! throughput, but no pixel goes missing ([ADR 8], one connection per host
//! may be all there is).
//!
//! A round is **interleaved**: a connection takes small pieces of whole lines
//! from the broadsides in turn, always from the one furthest behind in its
//! round, so every broadside is spread over the whole round. The copies a
//! point of interest adds to a pixel then reach the display at different
//! times, and no sprite waits a round for its turn.
//!
//! The broadsides come from a [`Fleet`]: when a sprite moves, a connection
//! fires the salvos that came with the change, once, then goes on with the
//! new broadsides at the same share of their rounds.
//!
//! [ADR 8]: ../../docs/adr/0008-plain-text-pixelflut-one-connection-per-host.md

use std::io::{self, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use pixelgischt::{Broadside, display};

use crate::fleet::{Broadsides, Fleet};

/// Bytes handed to the socket per write, about: pieces are gathered until the
/// next might not fit. Small enough to notice a stop request and new
/// broadsides quickly, large enough that system calls do not dominate.
const CHUNK: usize = 64 * 1024;

/// Bytes taken from one broadside at a time, at most, cut back to whole
/// lines. Small, so that even a small sprite is spread over the round.
const PIECE: usize = 1024;

/// Waiting after a failed connection, doubling up to [`MAX_BACKOFF`].
pub const MIN_BACKOFF: Duration = Duration::from_millis(100);
pub const MAX_BACKOFF: Duration = Duration::from_secs(5);

/// How often a connection with nothing to draw looks for new broadsides.
const IDLE: Duration = Duration::from_millis(10);

/// A connection that lasted this long counts as working: after it fails,
/// waiting starts over at [`MIN_BACKOFF`].
const HEALTHY: Duration = Duration::from_secs(1);

/// The first line start in `bytes` at or after `offset`; the end if there is
/// none.
fn line_start(bytes: &[u8], offset: usize) -> usize {
    if offset == 0 || offset >= bytes.len() {
        return offset.min(bytes.len());
    }
    match bytes[offset - 1..].iter().position(|&b| b == b'\n') {
        Some(newline) => offset + newline,
        None => bytes.len(),
    }
}

/// Where the piece of `bytes` starting at the line start `offset` ends: after
/// the last whole line within [`PIECE`] bytes, or after the first line if
/// that alone is longer.
fn piece_end(bytes: &[u8], offset: usize) -> usize {
    let end = (offset + PIECE).min(bytes.len());
    if end == bytes.len() {
        // A broadside ends with a line break.
        return end;
    }
    match bytes[offset..end].iter().rposition(|&b| b == b'\n') {
        Some(newline) => offset + newline + 1,
        None => line_start(bytes, end),
    }
}

/// The line start at `share` (0 to 1) of `bytes`.
fn at_share(bytes: &[u8], share: f64) -> usize {
    let offset = (bytes.len() as f64 * share.clamp(0.0, 1.0)) as usize;
    let offset = line_start(bytes, offset);
    // At the very end means the start of the next round.
    if offset >= bytes.len() { 0 } else { offset }
}

/// What a connection fires and where in its round each broadside is.
#[derive(Clone, Debug)]
pub struct Aim {
    generation: u64,
    broadsides: Broadsides,
    /// Per broadside: where its next piece starts, always a line start.
    offsets: Vec<usize>,
    /// Per broadside: rounds done plus the share of the current one. The
    /// next piece comes from the broadside with the least.
    progress: Vec<f64>,
    /// Salvos taken up but not yet fired whole.
    salvos: Vec<Arc<Broadside>>,
    /// The next write, gathered from pieces.
    buffer: Vec<u8>,
}

impl Aim {
    /// Aim of connection `index` of `count`: every broadside starts at
    /// `index / count` of its round, so connections are spread out.
    pub fn new(fleet: &Fleet, index: usize, count: usize) -> Aim {
        let (generation, broadsides) = fleet.load();
        let share = index as f64 / count.max(1) as f64;
        let mut aim = Aim {
            generation,
            broadsides,
            offsets: Vec::new(),
            progress: Vec::new(),
            salvos: Vec::new(),
            buffer: Vec::with_capacity(CHUNK + PIECE),
        };
        let shares = vec![share; aim.broadsides.len()];
        aim.start_at(&shares);
        aim
    }

    /// Puts every broadside at its share of its round.
    fn start_at(&mut self, shares: &[f64]) {
        self.offsets = self
            .broadsides
            .iter()
            .zip(shares)
            .map(|(b, &share)| at_share(b.bytes(), share))
            .collect();
        self.progress = self
            .broadsides
            .iter()
            .zip(&self.offsets)
            .map(|(b, &offset)| share_of(b, offset))
            .collect();
    }

    /// Takes up the fleet's current broadsides and the salvos since, if
    /// they changed. Each broadside goes on at the share of its round it had
    /// reached; one that is new starts where the others are on average.
    fn follow(&mut self, fleet: &Fleet) {
        if fleet.generation() == self.generation {
            return;
        }
        let (generation, broadsides, salvos) = fleet.load_since(self.generation);
        self.salvos.extend(salvos);
        let reached: Vec<f64> = self
            .broadsides
            .iter()
            .zip(&self.offsets)
            .map(|(b, &offset)| share_of(b, offset))
            .collect();
        let average = if reached.is_empty() {
            0.0
        } else {
            reached.iter().sum::<f64>() / reached.len() as f64
        };
        let shares: Vec<f64> = (0..broadsides.len())
            .map(|i| reached.get(i).copied().unwrap_or(average))
            .collect();
        self.generation = generation;
        self.broadsides = broadsides;
        self.start_at(&shares);
    }

    /// Gathers the next write from pieces of the broadsides. Returns whether
    /// there is anything to write.
    fn load(&mut self) -> bool {
        self.buffer.clear();
        while self.buffer.len() + PIECE <= CHUNK {
            let behind = self
                .broadsides
                .iter()
                .zip(&self.progress)
                .enumerate()
                .filter(|(_, (b, _))| !b.is_empty())
                .min_by(|(_, (_, a)), (_, (_, b))| a.total_cmp(b))
                .map(|(i, _)| i);
            let Some(i) = behind else {
                break;
            };
            let bytes = self.broadsides[i].bytes();
            let start = self.offsets[i];
            let end = piece_end(bytes, start);
            self.buffer.extend_from_slice(&bytes[start..end]);
            let rounds = self.progress[i].floor();
            if end >= bytes.len() {
                self.offsets[i] = 0;
                self.progress[i] = rounds + 1.0;
            } else {
                self.offsets[i] = end;
                self.progress[i] = rounds + end as f64 / bytes.len() as f64;
            }
        }
        !self.buffer.is_empty()
    }
}

/// How far `offset` is into the round of `broadside`, 0 to 1.
fn share_of(broadside: &Broadside, offset: usize) -> f64 {
    let len = broadside.bytes().len();
    if len == 0 {
        0.0
    } else {
        offset as f64 / len as f64
    }
}

/// What the sailor wrote to the display, over all its connections, since
/// it started: `PX` lines and bytes (ADR 21).
#[derive(Debug, Default)]
pub struct Tally {
    pixels: AtomicU64,
    bytes: AtomicU64,
}

impl Tally {
    pub fn new() -> Tally {
        Tally::default()
    }

    /// Counts `written`, whole lines that went to the display.
    pub fn add(&self, written: &[u8]) {
        let lines = written.iter().filter(|&&b| b == b'\n').count();
        self.pixels.fetch_add(lines as u64, Ordering::Relaxed);
        self.bytes
            .fetch_add(written.len() as u64, Ordering::Relaxed);
    }

    /// The `PX` lines and bytes so far.
    pub fn read(&self) -> (u64, u64) {
        (
            self.pixels.load(Ordering::Relaxed),
            self.bytes.load(Ordering::Relaxed),
        )
    }
}

/// Fires the fleet's broadsides at `out`, round after round, interleaved,
/// from where `aim` is, until `stop` is set or a write fails. New broadsides
/// in the fleet are taken up at the next write, after firing their salvos
/// once. `aim` is left where it got to; a salvo cut by a failed write is
/// fired again whole. Every write ends on a whole line; those that succeed
/// are counted in `tally`.
pub fn fire(
    out: &mut impl Write,
    fleet: &Fleet,
    aim: &mut Aim,
    tally: &Tally,
    stop: &AtomicBool,
) -> io::Result<()> {
    while !stop.load(Ordering::Relaxed) {
        aim.follow(fleet);
        if !aim.salvos.is_empty() {
            for salvo in &aim.salvos {
                out.write_all(salvo.bytes())?;
                tally.add(salvo.bytes());
            }
            aim.salvos.clear();
        }
        if !aim.load() {
            // Nothing to draw: wait instead of spinning.
            thread::sleep(IDLE);
            continue;
        }
        out.write_all(&aim.buffer)?;
        tally.add(&aim.buffer);
    }
    Ok(())
}

/// One connection to the display, kept up until `stop` is set: connects,
/// streams, and on failure waits and reconnects, going on at the next line.
///
/// `first` is an already open connection to start with, if any. What is
/// written is counted in `tally`.
pub fn run_connection(
    display: &str,
    index: usize,
    fleet: &Fleet,
    mut aim: Aim,
    first: Option<TcpStream>,
    tally: &Tally,
    stop: &AtomicBool,
) {
    let mut backoff = MIN_BACKOFF;
    let mut next = first;
    while !stop.load(Ordering::Relaxed) {
        let mut stream = match next.take().map_or_else(|| display::connect(display), Ok) {
            Ok(stream) => stream,
            Err(e) => {
                crate::warn!("sailor: connection {index}: connecting to {display}: {e}");
                thread::sleep(backoff);
                backoff = (backoff * 2).min(MAX_BACKOFF);
                continue;
            }
        };
        let connected = Instant::now();
        let Err(e) = fire(&mut stream, fleet, &mut aim, tally, stop) else {
            return;
        };
        // A refused connection still takes the first writes into the socket
        // buffer before it fails, so having written proves nothing; lasting
        // a while does.
        if connected.elapsed() >= HEALTHY {
            backoff = MIN_BACKOFF;
        }
        crate::warn!("sailor: connection {index}: {e}");
        // What the failed write carried is lost with the connection; the
        // next one goes on with the following lines.
        thread::sleep(backoff);
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixelgischt::{Color, Image};
    use rand::rngs::Xoshiro256PlusPlus;
    use rand::{RngExt, SeedableRng};
    use std::collections::HashMap;

    fn broadside(width: u32, height: u32, seed: u64) -> Arc<Broadside> {
        broadside_at(width, height, 0, seed)
    }

    fn broadside_at(width: u32, height: u32, x: i32, seed: u64) -> Arc<Broadside> {
        let image = Image::new(
            width,
            height,
            vec![Some(Color::from_u32(0xabcdef)); (width * height) as usize],
        )
        .unwrap();
        let mut b = Broadside::new();
        b.render(
            &image,
            x,
            0,
            (1000, 1000),
            &mut Xoshiro256PlusPlus::seed_from_u64(seed),
        );
        Arc::new(b)
    }

    fn is_line_start(bytes: &[u8], offset: usize) -> bool {
        offset == 0 || bytes[offset - 1] == b'\n'
    }

    fn lines(bytes: &[u8]) -> Vec<&str> {
        std::str::from_utf8(bytes).unwrap().lines().collect()
    }

    #[test]
    fn line_starts_and_pieces() {
        let bytes = b"PX 1 2 000000\nPX 10 20 ffffff\n";
        assert_eq!(line_start(bytes, 0), 0);
        assert_eq!(line_start(bytes, 1), 14);
        assert_eq!(line_start(bytes, 14), 14);
        assert_eq!(line_start(bytes, 15), bytes.len());
        assert_eq!(line_start(bytes, 99), bytes.len());
        // Short broadside: one piece.
        assert_eq!(piece_end(bytes, 0), bytes.len());
        // Long one: whole lines, at most a piece.
        let long = broadside(100, 100, 1);
        let bytes = long.bytes();
        let end = piece_end(bytes, 0);
        assert!(end <= PIECE && end > PIECE - 40);
        assert!(is_line_start(bytes, end));
        let next = piece_end(bytes, end);
        assert!(next - end <= PIECE && is_line_start(bytes, next));
    }

    #[test]
    fn connections_start_spread_out_at_line_starts() {
        let fleet = Fleet::new(vec![broadside(10, 10, 1), broadside(30, 20, 2)]);
        let first = Aim::new(&fleet, 0, 4);
        assert_eq!(first.offsets, [0, 0]);
        let third = Aim::new(&fleet, 2, 4);
        for (b, &offset) in third.broadsides.iter().zip(&third.offsets) {
            assert!(is_line_start(b.bytes(), offset));
            let share = offset as f64 / b.bytes().len() as f64;
            assert!((share - 0.5).abs() < 0.03, "{share}");
        }
    }

    /// Accepts everything, up to `limit` bytes.
    fn capture(fleet: &Fleet, aim: &mut Aim, limit: usize) -> Vec<u8> {
        let mut sink = Sink::new(limit);
        let _ = fire(
            &mut sink,
            fleet,
            aim,
            &Tally::new(),
            &AtomicBool::new(false),
        );
        sink.written
    }

    #[test]
    fn a_round_holds_every_line_once_spread_over_the_round() {
        let broadsides = vec![
            broadside(100, 100, 1),
            broadside_at(30, 30, 200, 2),
            broadside_at(60, 20, 400, 3),
        ];
        let round: usize = broadsides.iter().map(|b| b.bytes().len()).sum();
        let fleet = Fleet::new(broadsides.clone());
        let mut aim = Aim::new(&fleet, 0, 1);
        let out = capture(&fleet, &mut aim, round * 2);
        // Two rounds, each of them all lines once.
        let mut want: Vec<&str> = broadsides.iter().flat_map(|b| lines(b.bytes())).collect();
        want.sort_unstable();
        for half in [&out[..round], &out[round..]] {
            assert!(half.ends_with(b"\n"));
            let mut got = lines(half);
            got.sort_unstable();
            assert_eq!(got, want);
        }
        // Spread: every quarter of a round has about a quarter of each
        // broadside's lines.
        let first = lines(&out[..round]);
        let quarter = first.len() / 4;
        for b in &broadsides {
            let own: std::collections::HashSet<&str> = lines(b.bytes()).into_iter().collect();
            for q in 0..4 {
                let n = first[q * quarter..(q + 1) * quarter]
                    .iter()
                    .filter(|l| own.contains(*l))
                    .count();
                let share = n as f64 / own.len() as f64;
                assert!((0.15..=0.35).contains(&share), "{share}");
            }
        }
    }

    #[test]
    fn copies_of_a_pixel_are_spread_over_the_round() {
        // Many small broadsides, as many sprites: before interleaving, all
        // lines of one came within its own short slot of the round.
        let broadsides: Vec<_> = (0..16)
            .map(|i| broadside_at(40, 40, i * 50, i as u64))
            .collect();
        let round: usize = broadsides.iter().map(|b| b.bytes().len()).sum();
        let fleet = Fleet::new(broadsides.clone());
        let mut aim = Aim::new(&fleet, 0, 1);
        let out = capture(&fleet, &mut aim, round);
        let all = lines(&out);
        let mut first_last: HashMap<usize, (usize, usize)> = HashMap::new();
        for (n, line) in all.iter().enumerate() {
            let x: i32 = line.split(' ').nth(1).unwrap().parse().unwrap();
            let entry = first_last.entry((x / 50) as usize).or_insert((n, n));
            entry.1 = n;
        }
        for (b, (first, last)) in first_last {
            let span = (last - first) as f64 / all.len() as f64;
            assert!(span > 0.9, "broadside {b} spans {span}");
        }
    }

    #[test]
    fn the_tally_counts_what_was_written_whole() {
        let fleet = Fleet::new(vec![broadside(40, 40, 1), broadside(7, 7, 2)]);
        let mut aim = Aim::new(&fleet, 0, 1);
        let tally = Tally::new();
        // A few writes, then one cut short, which is not counted.
        let mut sink = Sink::new(CHUNK * 3 + 5);
        assert!(fire(&mut sink, &fleet, &mut aim, &tally, &AtomicBool::new(false)).is_err());
        let (pixels, bytes) = tally.read();
        assert!(
            bytes >= CHUNK as u64 && bytes < sink.written.len() as u64,
            "{bytes}"
        );
        let whole = &sink.written[..bytes as usize];
        assert!(whole.ends_with(b"\n"));
        assert_eq!(lines(whole).len() as u64, pixels);
        // Salvos count too.
        let tally = Tally::new();
        tally.add(b"PX 1 2 ffffff\nPX 3 4 000000\n");
        assert_eq!(tally.read(), (2, 28));
    }

    #[test]
    fn after_a_failed_write_every_broadside_is_at_a_line_start() {
        let fleet = Fleet::new(vec![broadside(40, 40, 1), broadside(7, 7, 2)]);
        let mut aim = Aim::new(&fleet, 0, 1);
        let mut sink = Sink::new(25); // somewhere inside the second line
        assert!(
            fire(
                &mut sink,
                &fleet,
                &mut aim,
                &Tally::new(),
                &AtomicBool::new(false)
            )
            .is_err()
        );
        for (b, &offset) in aim.broadsides.iter().zip(&aim.offsets) {
            assert!(is_line_start(b.bytes(), offset));
        }
    }

    #[test]
    fn following_keeps_shares_and_starts_new_broadsides_at_the_average() {
        let old = vec![broadside(10, 10, 1), broadside(20, 20, 2)];
        let fleet = Fleet::new(old.clone());
        let mut aim = Aim::new(&fleet, 1, 2);
        let new = vec![
            broadside(40, 40, 3),
            Arc::new(Broadside::new()),
            broadside(30, 30, 4),
        ];
        fleet.store(new.clone(), None);
        aim.follow(&fleet);
        let share = |i: usize| aim.offsets[i] as f64 / new[i].bytes().len() as f64;
        assert!((share(0) - 0.5).abs() < 0.03, "{}", share(0));
        // An empty broadside has nothing to fire.
        assert_eq!(aim.offsets[1], 0);
        // New: where the others were on average.
        assert!((share(2) - 0.5).abs() < 0.03, "{}", share(2));
        // Fewer broadsides than before.
        fleet.store(vec![broadside(5, 5, 5)], None);
        aim.follow(&fleet);
        assert_eq!(aim.offsets.len(), 1);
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
        let _ = fire(
            &mut sink,
            &fleet,
            &mut aim,
            &Tally::new(),
            &AtomicBool::new(false),
        );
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
            let result = fire(
                &mut sink,
                &fleet,
                &mut aim,
                &Tally::new(),
                &AtomicBool::new(false),
            );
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
        let _ = fire(
            &mut sink,
            &fleet,
            &mut aim,
            &Tally::new(),
            &AtomicBool::new(false),
        );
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
        assert!(
            fire(
                &mut cut,
                &fleet,
                &mut aim,
                &Tally::new(),
                &AtomicBool::new(false)
            )
            .is_err()
        );
        let mut sink = Sink::new(salvo.bytes().len() + 5);
        let _ = fire(
            &mut sink,
            &fleet,
            &mut aim,
            &Tally::new(),
            &AtomicBool::new(false),
        );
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
                let result = fire(
                    &mut out,
                    &fleet,
                    &mut aim,
                    &Tally::new(),
                    &AtomicBool::new(false),
                );
                assert!(result.is_err());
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
