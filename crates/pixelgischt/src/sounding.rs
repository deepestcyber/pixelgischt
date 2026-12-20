//! Reading the display back for the captain's soundings (ADR 36): which
//! pixels of a rectangle to read, and reading them with `PX x y` to count
//! those of a colour. Only the captain reads, on a connection of its own;
//! games stay blind.

use std::collections::HashMap;
use std::io::{self, BufReader, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use rand::SeedableRng;
use rand::rngs::Xoshiro256PlusPlus;

use crate::display::{self, Line};

/// How long a sample may take, from the first read sent to the last
/// answer.
pub const SAMPLE_TIMEOUT: Duration = Duration::from_secs(5);

/// Reads sent at once before their answers are read, so that neither side
/// waits for the other with full buffers.
const CHUNK: usize = 256;

/// Lines that are no answer to skip at most in a sample (some displays
/// greet first).
const MAX_SKIPPED_LINES: usize = 100;

#[derive(Debug, thiserror::Error)]
pub enum SampleError {
    #[error("reading from the display")]
    Io(#[from] io::Error),
    #[error("the display closed the connection while it was read")]
    Closed,
    #[error("the display answered {answered} of {asked} reads in time")]
    Silent { answered: usize, asked: usize },
    #[error("the display answered a read with '{0}'")]
    Garbled(String),
}

/// What a sample of the display found: how many pixels were read, and how
/// many of them had the colour asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    pub read: usize,
    pub ours: usize,
}

impl Sample {
    /// The share of the pixels read that had the colour, 0 to 1; 0 for none
    /// read.
    pub fn share(&self) -> f64 {
        if self.read == 0 {
            return 0.0;
        }
        self.ours as f64 / self.read as f64
    }
}

/// `count` different pixels of the rectangle at `x`, `y` of `width` ×
/// `height`, chosen at random from `seed`; all of them when it has no
/// more.
pub fn pick(x: u32, y: u32, width: u32, height: u32, count: usize, seed: u64) -> Vec<(u32, u32)> {
    let area = width as usize * height as usize;
    let mut rng = Xoshiro256PlusPlus::seed_from_u64(seed);
    rand::seq::index::sample(&mut rng, area, count.min(area))
        .into_iter()
        .map(|i| {
            let (i, w) = (i as u64, u64::from(width));
            (x + (i % w) as u32, y + (i / w) as u32)
        })
        .collect()
}

/// Reads `pixels` from the display over `stream` and counts those whose
/// colour is `colour` (`0xRRGGBB`; an alpha the display may add is left
/// out). Gives up after `timeout`; the stream's read timeout is cleared
/// again afterwards. Pixels outside the display may go unanswered.
pub fn sample(
    stream: &mut TcpStream,
    pixels: &[(u32, u32)],
    colour: u32,
    timeout: Duration,
) -> Result<Sample, SampleError> {
    let deadline = Instant::now() + timeout;
    let read = read_all(stream, pixels, colour & 0x00ff_ffff, deadline);
    stream.set_read_timeout(None)?;
    read
}

fn read_all(
    stream: &TcpStream,
    pixels: &[(u32, u32)],
    colour: u32,
    deadline: Instant,
) -> Result<Sample, SampleError> {
    let mut reader = BufReader::new(stream);
    let mut writer = stream;
    let mut found = Sample { read: 0, ours: 0 };
    let mut skipped = 0;
    let mut line = String::new();
    let mut before = display::until(stream, deadline);
    for chunk in pixels.chunks(CHUNK) {
        let mut reads = String::new();
        for (x, y) in chunk {
            reads.push_str(&format!("PX {x} {y}\n"));
        }
        writer.write_all(reads.as_bytes())?;
        // Each pixel asked for, until answered; answers to others are
        // skipped like any other line.
        let mut waiting: HashMap<(u32, u32), usize> = HashMap::new();
        for pixel in chunk {
            *waiting.entry(*pixel).or_default() += 1;
        }
        let mut left = chunk.len();
        while left > 0 {
            match display::read_line(&mut reader, &mut line, &mut before) {
                Ok(Line::End) => return Err(SampleError::Closed),
                Ok(Line::Cut) => return Err(SampleError::Garbled(line.trim_end().to_string())),
                Ok(Line::Whole) => {}
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    return Err(silent(found.read, pixels.len()));
                }
                Err(e) => return Err(e.into()),
            }
            match answer(&line)? {
                Some((pixel, got)) if waiting.get(&pixel).is_some_and(|n| *n > 0) => {
                    *waiting.get_mut(&pixel).expect("checked above") -= 1;
                    left -= 1;
                    found.read += 1;
                    if got == colour {
                        found.ours += 1;
                    }
                }
                _ => {
                    skipped += 1;
                    if skipped > MAX_SKIPPED_LINES {
                        return Err(silent(found.read, pixels.len()));
                    }
                }
            }
        }
    }
    Ok(found)
}

fn silent(answered: usize, asked: usize) -> SampleError {
    SampleError::Silent { answered, asked }
}

/// A pixel read back: where, and its colour as `0xRRGGBB`.
type Read = ((u32, u32), u32);

/// The pixel and its colour from an answer `PX x y rrggbb` (or
/// `rrggbbaa`); none for a line that is no answer to a read; an error for
/// one that starts as an answer and does not parse.
fn answer(line: &str) -> Result<Option<Read>, SampleError> {
    let line = line.trim_end();
    let Some(rest) = line.strip_prefix("PX ") else {
        return Ok(None);
    };
    let garbled = || SampleError::Garbled(line.to_string());
    let mut parts = rest.split_whitespace();
    let (Some(x), Some(y), Some(hex), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(garbled());
    };
    let (Ok(x), Ok(y)) = (x.parse(), y.parse()) else {
        return Err(garbled());
    };
    if !matches!(hex.len(), 6 | 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(garbled());
    }
    let rgb = u32::from_str_radix(&hex[..6], 16).map_err(|_| garbled())?;
    Ok(Some(((x, y), rgb)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufRead;
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn picks_different_pixels_inside_the_rectangle_the_same_for_a_seed() {
        let pixels = pick(10, 20, 30, 40, 400, 7);
        assert_eq!(pixels.len(), 400);
        let mut seen = pixels.clone();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), 400);
        assert!(
            pixels
                .iter()
                .all(|&(x, y)| (10..40).contains(&x) && (20..60).contains(&y))
        );
        assert_eq!(pick(10, 20, 30, 40, 400, 7), pixels);
        assert_ne!(pick(10, 20, 30, 40, 400, 8), pixels);
        // A small rectangle: all of it.
        let mut all = pick(5, 5, 2, 3, 400, 7);
        all.sort_unstable();
        assert_eq!(all, [(5, 5), (5, 6), (5, 7), (6, 5), (6, 6), (6, 7)]);
        assert!(pick(0, 0, 0, 9, 10, 1).is_empty());
    }

    #[test]
    fn reads_answers() {
        assert_eq!(answer("PX 1 2 ff0080\n").unwrap(), Some(((1, 2), 0xff0080)));
        assert_eq!(
            answer("PX 3 4 FF0080ff\r\n").unwrap(),
            Some(((3, 4), 0xff0080))
        );
        assert_eq!(answer("SIZE 1 2\n").unwrap(), None);
        assert_eq!(answer("Welcome\n").unwrap(), None);
        for garbled in [
            "PX 1 2\n",
            "PX a 2 ff0080\n",
            "PX 1 2 ff00\n",
            "PX 1 2 gg0080\n",
            "PX 1 2 ff0080 9\n",
        ] {
            assert!(
                matches!(answer(garbled), Err(SampleError::Garbled(_))),
                "{garbled}"
            );
        }
    }

    #[test]
    fn a_share_of_none_read_is_none() {
        assert_eq!(Sample { read: 0, ours: 0 }.share(), 0.0);
        assert_eq!(Sample { read: 4, ours: 1 }.share(), 0.25);
    }

    /// A display that reads what is asked and answers with `answer` for
    /// each line, after `greeting`.
    fn display(greeting: &'static str, answer: fn(&str) -> Option<String>) -> TcpStream {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut out = &stream;
            out.write_all(greeting.as_bytes()).unwrap();
            for line in BufReader::new(&stream).lines() {
                let Ok(line) = line else { return };
                if let Some(reply) = answer(&line)
                    && out.write_all(reply.as_bytes()).is_err()
                {
                    return;
                }
            }
        });
        TcpStream::connect(addr).unwrap()
    }

    /// Red where x is even, else black.
    fn stripes(line: &str) -> Option<String> {
        let mut parts = line.split_whitespace().skip(1);
        let (x, y): (u32, u32) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
        Some(format!(
            "PX {x} {y} {}\n",
            if x % 2 == 0 { "ff0000" } else { "000000" }
        ))
    }

    #[test]
    fn counts_the_pixels_of_the_colour_over_several_chunks() {
        let mut stream = display("Hello, flood me\n", stripes);
        let pixels = pick(0, 0, 40, 40, 1000, 3);
        let even = pixels.iter().filter(|(x, _)| x % 2 == 0).count();
        let found = sample(&mut stream, &pixels, 0xff0000, SAMPLE_TIMEOUT).unwrap();
        assert_eq!(
            found,
            Sample {
                read: 1000,
                ours: even
            }
        );
        // The alpha byte of the colour asked for does not count.
        let found = sample(&mut stream, &pixels, 0xccff0000, SAMPLE_TIMEOUT).unwrap();
        assert_eq!(found.ours, even);
        // The connection goes on as before.
        assert_eq!(stream.read_timeout().unwrap(), None);
    }

    #[test]
    fn a_display_that_does_not_answer_is_silent() {
        let mut stream = display("", |_| None);
        let started = Instant::now();
        let result = sample(
            &mut stream,
            &[(1, 1), (2, 2)],
            0,
            Duration::from_millis(200),
        );
        assert!(
            matches!(
                result,
                Err(SampleError::Silent {
                    answered: 0,
                    asked: 2
                })
            ),
            "{result:?}"
        );
        assert!(started.elapsed() < Duration::from_secs(2));
        // One that talks, but not of the pixels asked for.
        let mut stream = display("", |_| Some("PX 999 999 000000\n".into()));
        let result = sample(&mut stream, &[(1, 1)], 0, SAMPLE_TIMEOUT);
        assert!(
            matches!(result, Err(SampleError::Silent { .. })),
            "{result:?}"
        );
    }

    /// A display that answers every read with bytes and never a newline,
    /// a piece every `every`.
    fn babbler(endless: &'static [u8], every: Duration) -> TcpStream {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            while stream.write_all(endless).is_ok() {
                thread::sleep(every);
            }
        });
        TcpStream::connect(addr).unwrap()
    }

    #[test]
    fn a_line_that_never_ends_gives_up_in_time() {
        let timeout = Duration::from_secs(1);
        for (endless, every) in [
            (&[b'7'; 64 << 10][..], Duration::ZERO),
            (&b"7"[..], Duration::from_millis(20)),
        ] {
            let mut stream = babbler(endless, every);
            let started = Instant::now();
            let result = sample(&mut stream, &[(1, 1)], 0, timeout);
            assert!(result.is_err(), "{result:?}");
            // Near its time, not on and on: at most thrice it, so that a busy
            // machine has its slack.
            assert!(started.elapsed() < timeout * 3, "{:?}", started.elapsed());
        }
    }

    #[test]
    fn a_garbled_or_closed_display() {
        let mut stream = display("", |_| Some("PX 1 1 red\n".into()));
        assert!(matches!(
            sample(&mut stream, &[(1, 1)], 0, SAMPLE_TIMEOUT),
            Err(SampleError::Garbled(_))
        ));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || drop(listener.accept()));
        let mut stream = TcpStream::connect(addr).unwrap();
        assert!(matches!(
            sample(&mut stream, &[(1, 1)], 0, SAMPLE_TIMEOUT),
            Err(SampleError::Closed | SampleError::Io(_))
        ));
    }
}
