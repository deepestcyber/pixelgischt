//! The spyglass: sits between a sailor and the captain, passes every frame
//! on unchanged, and prints what each one says (ADR 9).
//!
//! Each frame is logged before it is passed on, so that the log shows the
//! talk in its order: an answer cannot be logged before what it answers.
//! A message the spyglass cannot decode still reaches the other side,
//! which ends the connection as it would without the spyglass.

pub mod config;

use std::fmt;
use std::io::{BufWriter, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::Mutex;
use std::thread;
use std::time::Instant;

use pixelgischt::protocol::{Order, ProtocolError, Report, decode, read_raw, write_raw};

/// Who sends the frames a [`relay`] passes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Sailor,
    Captain,
}

impl fmt::Display for Side {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Side::Sailor => "sailor ",
            Side::Captain => "captain",
        })
    }
}

/// Where the spyglass prints: one line per message, with the seconds since
/// it started, the connection and the side.
#[derive(Debug)]
pub struct Log<W> {
    start: Instant,
    out: Mutex<W>,
}

impl<W: Write> Log<W> {
    pub fn new(out: W) -> Log<W> {
        Log {
            start: Instant::now(),
            out: Mutex::new(out),
        }
    }

    /// Writes one line about connection `connection`.
    pub fn line(&self, connection: u64, side: Side, what: &str) {
        let seconds = self.start.elapsed().as_secs_f64();
        let mut out = self.out.lock().unwrap_or_else(|e| e.into_inner());
        // A log that cannot be written must not stop the frames.
        let _ = writeln!(out, "{seconds:12.6} #{connection} {side} {what}");
        let _ = out.flush();
    }

    pub fn into_inner(self) -> W {
        self.out.into_inner().unwrap_or_else(|e| e.into_inner())
    }
}

/// What a frame from `side` says, in one line. Image pixels are given as
/// their number of bytes only.
pub fn describe(side: Side, bytes: &[u8]) -> String {
    let described = match side {
        Side::Sailor => decode::<Report>(bytes).map(|report| format!("{report:?}")),
        Side::Captain => decode::<Order>(bytes).map(|order| match order {
            Order::Image {
                id,
                width,
                height,
                frames,
                pixels,
            } => format!(
                "Image {{ id: {id}, width: {width}, height: {height}, frames: {frames}, \
                 pixels: {} bytes }}",
                pixels.len()
            ),
            order => format!("{order:?}"),
        }),
    };
    described.unwrap_or_else(|e| format!("malformed, {} bytes: {e}", bytes.len()))
}

/// Logs each frame from `input` and passes it on to `out`, until `input`
/// ends or a frame cannot be read or passed on. A frame is logged before
/// it goes out, in one write.
pub fn relay<W: Write>(
    input: &mut impl Read,
    out: &mut impl Write,
    connection: u64,
    side: Side,
    log: &Log<W>,
) -> Result<(), ProtocolError> {
    let mut out = BufWriter::new(out);
    while let Some(bytes) = read_raw(input)? {
        log.line(connection, side, &describe(side, &bytes));
        write_raw(&mut out, &bytes)?;
        out.flush()?;
    }
    Ok(())
}

/// Watches connection `connection` between `sailor` and `captain` both
/// ways, until either side ends it; then ends it on the other side too.
pub fn watch<W: Write + Send>(
    sailor: &TcpStream,
    captain: &TcpStream,
    connection: u64,
    log: &Log<W>,
) {
    // Frames go on at once, not held back to fill a packet.
    for stream in [sailor, captain] {
        if let Err(e) = stream.set_nodelay(true) {
            log.line(connection, Side::Sailor, &format!("no TCP_NODELAY: {e}"));
        }
    }
    let one_way = |from: &TcpStream, to: &TcpStream, side: Side| {
        let ended = relay(&mut &*from, &mut &*to, connection, side, log);
        let how = match ended {
            Ok(()) => "closed the connection".to_string(),
            Err(e) => format!("ended: {e}"),
        };
        log.line(connection, side, &how);
        // Wakes the other direction, which reads from these streams too.
        let _ = from.shutdown(Shutdown::Both);
        let _ = to.shutdown(Shutdown::Both);
    };
    thread::scope(|scope| {
        scope.spawn(|| one_way(sailor, captain, Side::Sailor));
        one_way(captain, sailor, Side::Captain);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixelgischt::protocol::write_frame;

    fn log_lines(log: Log<Vec<u8>>) -> Vec<String> {
        String::from_utf8(log.into_inner())
            .unwrap()
            .lines()
            .map(|line| line.split_once(" #").unwrap().1.to_string())
            .collect()
    }

    #[test]
    fn frames_pass_unchanged_and_are_described() {
        let mut wire = Vec::new();
        write_frame(&mut wire, &Order::Remove { sprite: 3 }).unwrap();
        write_frame(&mut wire, &Order::Tick { n: 1, t: 2 }).unwrap();
        let log = Log::new(Vec::new());
        let mut out = Vec::new();
        relay(&mut &wire[..], &mut out, 7, Side::Captain, &log).unwrap();
        assert_eq!(out, wire);
        assert_eq!(
            log_lines(log),
            [
                "7 captain Remove { sprite: 3 }",
                "7 captain Tick { n: 1, t: 2 }"
            ]
        );
    }

    /// Where a relay passes frames on: on each write, notes how many lines
    /// the log has then.
    struct Peer<'a> {
        log: &'a Log<Vec<u8>>,
        seen: Vec<usize>,
    }

    impl Write for Peer<'_> {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let lines = self
                .log
                .out
                .lock()
                .unwrap()
                .iter()
                .filter(|&&b| b == b'\n')
                .count();
            self.seen.push(lines);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_frame_is_logged_before_the_other_side_has_it() {
        // Else an answer to it, logged by the other direction, could be
        // logged before it.
        let mut wire = Vec::new();
        write_frame(&mut wire, &Report::Ping { sent: 1 }).unwrap();
        write_frame(&mut wire, &Report::Ping { sent: 2 }).unwrap();
        let log = Log::new(Vec::new());
        let mut peer = Peer {
            log: &log,
            seen: Vec::new(),
        };
        relay(&mut &wire[..], &mut peer, 1, Side::Sailor, &log).unwrap();
        assert_eq!(peer.seen, [1, 2]);
    }

    #[test]
    fn sailors_frames_are_reports() {
        let mut wire = Vec::new();
        write_frame(&mut wire, &Report::Ping { sent: 5 }).unwrap();
        let log = Log::new(Vec::new());
        relay(&mut &wire[..], &mut Vec::new(), 1, Side::Sailor, &log).unwrap();
        assert_eq!(log_lines(log), ["1 sailor  Ping { sent: 5 }"]);
    }

    #[test]
    fn image_pixels_are_counted_not_printed() {
        let image = Order::Image {
            id: 4,
            width: 2,
            height: 1,
            frames: 3,
            pixels: vec![9; 24],
        };
        let mut wire = Vec::new();
        write_frame(&mut wire, &image).unwrap();
        let bytes = wire.split_off(4);
        assert_eq!(
            describe(Side::Captain, &bytes),
            "Image { id: 4, width: 2, height: 1, frames: 3, pixels: 24 bytes }"
        );
    }

    #[test]
    fn malformed_frames_are_passed_on_and_reported() {
        // Variant 200 is no order.
        let wire = [1, 0, 0, 0, 200];
        let log = Log::new(Vec::new());
        let mut out = Vec::new();
        relay(&mut &wire[..], &mut out, 2, Side::Captain, &log).unwrap();
        assert_eq!(out, wire);
        let lines = log_lines(log);
        assert_eq!(lines.len(), 1);
        assert!(
            lines[0].starts_with("2 captain malformed, 1 bytes: a frame does not decode"),
            "{}",
            lines[0]
        );
    }

    #[test]
    fn a_frame_cut_short_ends_the_relay() {
        let log = Log::new(Vec::new());
        let mut out = Vec::new();
        assert!(matches!(
            relay(&mut &[5, 0, 0, 0, 1][..], &mut out, 1, Side::Sailor, &log),
            Err(ProtocolError::Truncated)
        ));
        assert!(out.is_empty());
        assert!(log_lines(log).is_empty());
    }
}
