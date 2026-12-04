//! The Pixelflut TCP server: one thread per client connection, all drawing on
//! one shared canvas.

use std::io::{self, BufWriter, ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crate::canvas::Canvas;
use crate::protocol::{self, LineSplitter, Request};

/// Size of the read buffer per connection.
const READ_BUFFER: usize = 64 * 1024;

/// Pause after a failed `accept`, e.g. when out of file descriptors, so the
/// accept loop does not spin.
const ACCEPT_BACKOFF: Duration = Duration::from_millis(50);

/// Accepts connections forever, serving each on its own thread.
///
/// Errors of a single connection end only that connection.
pub fn serve(listener: TcpListener, canvas: Arc<Canvas>) {
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => spawn_connection(stream, Arc::clone(&canvas)),
            Err(e) => {
                eprintln!("drydock: accepting a connection failed: {e}");
                thread::sleep(ACCEPT_BACKOFF);
            }
        }
    }
}

fn spawn_connection(stream: TcpStream, canvas: Arc<Canvas>) {
    let spawned = thread::Builder::new()
        .name("pf-connection".into())
        .spawn(move || {
            let peer = stream
                .peer_addr()
                .map_or_else(|_| "unknown peer".to_string(), |a| a.to_string());
            if let Err(e) = serve_stream(stream, &canvas)
                && !is_disconnect(&e)
            {
                eprintln!("drydock: connection {peer}: {e}");
            }
        });
    if let Err(e) = spawned {
        eprintln!("drydock: starting a connection thread failed: {e}");
    }
}

fn serve_stream(stream: TcpStream, canvas: &Canvas) -> io::Result<()> {
    stream.set_nodelay(true)?;
    let writer = stream.try_clone()?;
    handle(stream, writer, canvas)
}

/// A client going away mid-stream is normal, not worth a log line.
fn is_disconnect(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::BrokenPipe
    )
}

/// Serves one connection until the client closes it: reads request lines,
/// applies them to the canvas and writes the answers.
///
/// Invalid and overlong lines are dropped; the connection stays open.
/// Answers are flushed after each chunk read, so pipelined requests are
/// answered in batches.
pub fn handle<R: Read, W: Write>(mut reader: R, writer: W, canvas: &Canvas) -> io::Result<()> {
    let mut out = BufWriter::new(writer);
    let mut lines = LineSplitter::new();
    let mut buf = vec![0; READ_BUFFER];
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        let mut write_error = None;
        lines.feed(&buf[..n], |line| {
            if write_error.is_none()
                && let Err(e) = respond(line, canvas, &mut out)
            {
                write_error = Some(e);
            }
        });
        if let Some(e) = write_error {
            return Err(e);
        }
        out.flush()?;
    }
    out.flush()
}

fn respond(line: &[u8], canvas: &Canvas, out: &mut impl Write) -> io::Result<()> {
    match protocol::parse(line) {
        Ok(Request::Set { x, y, color }) => {
            canvas.set(x, y, color);
        }
        Ok(Request::Get { x, y }) => {
            if let Some(color) = canvas.get(x, y) {
                writeln!(out, "PX {x} {y} {:06x}", color.to_u32())?;
            }
        }
        Ok(Request::Size) => writeln!(out, "SIZE {} {}", canvas.width(), canvas.height())?,
        Ok(Request::Help) => out.write_all(protocol::HELP.as_bytes())?,
        // Dropped; counted once statistics exist (plan 0001, part 6).
        Err(_) => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Color;

    fn run(canvas: &Canvas, input: &[u8]) -> String {
        let mut out = Vec::new();
        handle(input, &mut out, canvas).unwrap();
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
        let mut out = Vec::new();
        handle(Trickle(b"PX 7 7 abcdef\nPX 7 7\nSIZE\n"), &mut out, &canvas).unwrap();
        assert_eq!(out, b"PX 7 7 abcdef\nSIZE 8 8\n");
    }
}
