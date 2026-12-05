//! The Pixelflut TCP server: one thread per client connection, all drawing on
//! one shared canvas.

use std::collections::HashMap;
use std::io::{self, BufWriter, ErrorKind, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use crate::canvas::Canvas;
use crate::net;
use crate::protocol::{self, LineSplitter, Request};
use crate::stats::{Connection, Counts, Stats};

/// Size of the read buffer per connection.
const READ_BUFFER: usize = 64 * 1024;

/// Accepts connections forever, serving each on its own thread.
///
/// With `max_per_host`, a connection beyond that many open ones from the same
/// IP address is closed right away, as some real displays do.
/// Errors of a single connection end only that connection.
pub fn serve(
    listener: TcpListener,
    canvas: Arc<Canvas>,
    stats: Arc<Stats>,
    max_per_host: Option<usize>,
) {
    let limit = Arc::new(HostLimit::new(max_per_host));
    net::accept_loop(listener, "pixelflut", move |stream| {
        let Some(_slot) = HostLimit::admit(&limit, &stream) else {
            stats.refuse();
            // Dropping the stream closes it.
            return Ok(());
        };
        serve_stream(stream, &canvas, &stats)
    });
}

/// Open connections per IP address, against an optional maximum.
#[derive(Debug)]
pub struct HostLimit {
    max: Option<usize>,
    open: Mutex<HashMap<IpAddr, usize>>,
}

/// A connection's place in its host's count; dropping it frees the place.
#[derive(Debug)]
pub struct HostSlot {
    limit: Arc<HostLimit>,
    ip: IpAddr,
}

impl HostLimit {
    pub fn new(max: Option<usize>) -> HostLimit {
        HostLimit {
            max,
            open: Mutex::new(HashMap::new()),
        }
    }

    /// A slot for the stream's host, or `None` if the host has the maximum
    /// open already. Without a known peer address, the stream is admitted.
    pub fn admit(limit: &Arc<HostLimit>, stream: &TcpStream) -> Option<HostSlot> {
        match stream.peer_addr() {
            Ok(peer) => HostLimit::admit_ip(limit, peer.ip()),
            Err(_) => Some(HostSlot {
                limit: Arc::clone(limit),
                ip: IpAddr::from([0, 0, 0, 0]),
            }),
        }
    }

    pub fn admit_ip(limit: &Arc<HostLimit>, ip: IpAddr) -> Option<HostSlot> {
        let mut open = limit.open();
        let count = open.entry(ip).or_insert(0);
        if limit.max.is_some_and(|max| *count >= max) {
            return None;
        }
        *count += 1;
        Some(HostSlot {
            limit: Arc::clone(limit),
            ip,
        })
    }

    fn open(&self) -> std::sync::MutexGuard<'_, HashMap<IpAddr, usize>> {
        // Plain counters stay usable after a panic elsewhere.
        self.open.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for HostSlot {
    fn drop(&mut self) {
        let mut open = self.limit.open();
        if let Some(count) = open.get_mut(&self.ip) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                open.remove(&self.ip);
            }
        }
    }
}

fn serve_stream(stream: TcpStream, canvas: &Canvas, stats: &Arc<Stats>) -> io::Result<()> {
    stream.set_nodelay(true)?;
    let peer = stream
        .peer_addr()
        .map_or_else(|_| "unknown".to_string(), |a| a.to_string());
    let connection = stats.connect(peer);
    let writer = stream.try_clone()?;
    handle(stream, writer, canvas, &connection)
}

/// Serves one connection until the client closes it: reads request lines,
/// applies them to the canvas and writes the answers.
///
/// Invalid and overlong lines are dropped; the connection stays open.
/// Answers are flushed after each chunk read, so pipelined requests are
/// answered in batches. The connection's counts are published after each
/// chunk too.
pub fn handle<R: Read, W: Write>(
    mut reader: R,
    writer: W,
    canvas: &Canvas,
    connection: &Connection,
) -> io::Result<()> {
    let mut out = BufWriter::new(writer);
    let mut lines = LineSplitter::new();
    let mut buf = vec![0; READ_BUFFER];
    let mut counts = Counts::default();
    let result = loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break out.flush(),
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => break Err(e),
        };
        let mut write_error = None;
        let overlong = lines.feed(&buf[..n], |line| {
            if write_error.is_none()
                && let Err(e) = respond(line, canvas, &mut out, &mut counts)
            {
                write_error = Some(e);
            }
        });
        counts.overlong += overlong as u64;
        connection.publish(&counts);
        if let Some(e) = write_error {
            break Err(e);
        }
        if let Err(e) = out.flush() {
            break Err(e);
        }
    };
    connection.publish(&counts);
    result
}

fn respond(
    line: &[u8],
    canvas: &Canvas,
    out: &mut impl Write,
    counts: &mut Counts,
) -> io::Result<()> {
    match protocol::parse(line) {
        Ok(Request::Set { x, y, color }) => {
            if canvas.set(x, y, color) {
                counts.pixels += 1;
            } else {
                counts.outside += 1;
            }
        }
        Ok(Request::Get { x, y }) => {
            counts.reads += 1;
            if let Some(color) = canvas.get(x, y) {
                writeln!(out, "PX {x} {y} {:06x}", color.to_u32())?;
            }
        }
        Ok(Request::Size) => writeln!(out, "SIZE {} {}", canvas.width(), canvas.height())?,
        Ok(Request::Help) => out.write_all(protocol::HELP.as_bytes())?,
        Err(_) => counts.invalid += 1,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Color;

    fn run(canvas: &Canvas, input: &[u8]) -> String {
        let stats = Stats::new(0);
        let connection = stats.connect("test".into());
        let mut out = Vec::new();
        handle(input, &mut out, canvas, &connection).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn set_then_get() {
        let canvas = Canvas::new(10, 10).unwrap();
        let out = run(&canvas, b"PX 3 4 12abef\nPX 3 4\n");
        assert_eq!(out, "PX 3 4 12abef\n");
        assert_eq!(canvas.get(3, 4), Some(Color::from_u32(0x12abef)));
    }

    #[test]
    fn get_answers_with_six_hex_digits() {
        let canvas = Canvas::new(2, 2).unwrap();
        assert_eq!(run(&canvas, b"PX 1 1\n"), "PX 1 1 000000\n");
    }

    #[test]
    fn size_and_help() {
        let canvas = Canvas::new(640, 480).unwrap();
        assert_eq!(run(&canvas, b"SIZE\n"), "SIZE 640 480\n");
        assert_eq!(run(&canvas, b"HELP\n"), protocol::HELP);
    }

    #[test]
    fn outside_the_canvas_is_ignored() {
        let canvas = Canvas::new(2, 2).unwrap();
        assert_eq!(run(&canvas, b"PX 2 0 ffffff\nPX 2 0\nSIZE\n"), "SIZE 2 2\n");
    }

    #[test]
    fn invalid_lines_are_dropped_and_the_rest_is_served() {
        let canvas = Canvas::new(4, 4).unwrap();
        let mut input = b"nonsense\nPX 1 1 zzzzzz\n".to_vec();
        input.extend(vec![b'x'; 10_000]);
        input.extend_from_slice(b"\nPX 1 1 ff0000\nPX 1 1\n");
        assert_eq!(run(&canvas, &input), "PX 1 1 ff0000\n");
    }

    #[test]
    fn last_line_without_break_is_not_served() {
        let canvas = Canvas::new(4, 4).unwrap();
        assert_eq!(run(&canvas, b"SIZE\nPX 0 0 ffffff"), "SIZE 4 4\n");
        assert_eq!(canvas.get(0, 0), Some(Color::BLACK));
    }

    /// A reader that hands out its input in small pieces, as TCP may.
    struct Trickle<'a>(&'a [u8]);

    impl Read for Trickle<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = self.0.len().min(buf.len()).min(3);
            buf[..n].copy_from_slice(&self.0[..n]);
            self.0 = &self.0[n..];
            Ok(n)
        }
    }

    #[test]
    fn requests_split_across_reads() {
        let canvas = Canvas::new(8, 8).unwrap();
        let stats = Stats::new(0);
        let connection = stats.connect("test".into());
        let mut out = Vec::new();
        handle(
            Trickle(b"PX 7 7 abcdef\nPX 7 7\nSIZE\n"),
            &mut out,
            &canvas,
            &connection,
        )
        .unwrap();
        assert_eq!(out, b"PX 7 7 abcdef\nSIZE 8 8\n");
    }

    #[test]
    fn counts_what_the_connection_did() {
        let canvas = Canvas::new(4, 4).unwrap();
        let stats = Stats::new(0);
        let connection = stats.connect("test".into());
        let mut input =
            b"PX 0 0 ffffff\nPX 1 1 ffffff\nPX 9 9 ffffff\nPX 0 0\nSIZE\nbad\n".to_vec();
        input.extend(vec![b'x'; 1000]);
        input.extend_from_slice(b"\n");
        handle(&input[..], Vec::new(), &canvas, &connection).unwrap();
        let report = stats.sample(std::time::Duration::from_secs(1));
        assert_eq!(
            report.connections[0].counts,
            Counts {
                pixels: 2,
                outside: 1,
                reads: 1,
                invalid: 1,
                overlong: 1
            }
        );
    }

    #[test]
    fn host_limit_admits_up_to_the_maximum_per_ip() {
        let limit = Arc::new(HostLimit::new(Some(2)));
        let a = IpAddr::from([10, 0, 0, 1]);
        let b = IpAddr::from([10, 0, 0, 2]);
        let first = HostLimit::admit_ip(&limit, a).unwrap();
        let _second = HostLimit::admit_ip(&limit, a).unwrap();
        assert!(HostLimit::admit_ip(&limit, a).is_none());
        // Another host has its own count.
        assert!(HostLimit::admit_ip(&limit, b).is_some());
        // A closed connection frees its place.
        drop(first);
        assert!(HostLimit::admit_ip(&limit, a).is_some());
    }

    #[test]
    fn no_host_limit_admits_everything() {
        let limit = Arc::new(HostLimit::new(None));
        let ip = IpAddr::from([10, 0, 0, 1]);
        let slots: Vec<_> = (0..100).map(|_| HostLimit::admit_ip(&limit, ip)).collect();
        assert!(slots.iter().all(Option::is_some));
    }
}
