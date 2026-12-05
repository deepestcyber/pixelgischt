//! The control connection: a line-based text protocol on a port of its own,
//! separate from Pixelflut, for tools and agents.

use std::io::{self, BufWriter, ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;

use crate::canvas::Canvas;
use crate::net;
use crate::protocol::LineSplitter;
use crate::screenshot::Screenshots;
use crate::stats::Stats;

pub const HELP: &str = "\
drydock control connection
SCREENSHOT  write a PNG of the canvas, answered with OK <absolute path>
STATS       statistics of the last second, one line each for the total, every
            open connection and every fog area, then END
HELP        this text
Errors are answered with ERR <reason>.
";

/// Accepts control connections forever, serving each on its own thread.
pub fn serve(
    listener: TcpListener,
    canvas: Arc<Canvas>,
    screenshots: Arc<Screenshots>,
    stats: Arc<Stats>,
) {
    net::accept_loop(listener, "control", move |stream: TcpStream| {
        let writer = stream.try_clone()?;
        handle(stream, writer, &canvas, &screenshots, &stats)
    });
}

/// Serves one control connection until the client closes it.
pub fn handle<R: Read, W: Write>(
    mut reader: R,
    writer: W,
    canvas: &Canvas,
    screenshots: &Screenshots,
    stats: &Stats,
) -> io::Result<()> {
    let mut out = BufWriter::new(writer);
    let mut lines = LineSplitter::new();
    let mut buf = [0; 4096];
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
                && let Err(e) = respond(line, canvas, screenshots, stats, &mut out)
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

fn respond(
    line: &[u8],
    canvas: &Canvas,
    screenshots: &Screenshots,
    stats: &Stats,
    out: &mut impl Write,
) -> io::Result<()> {
    match line.trim_ascii() {
        b"" => Ok(()),
        b"SCREENSHOT" => match screenshots.take(canvas) {
            Ok(path) => writeln!(out, "OK {}", path.display()),
            Err(e) => writeln!(out, "ERR {e}"),
        },
        b"STATS" => writeln!(out, "{}END", stats.latest()),
        b"HELP" => out.write_all(HELP.as_bytes()),
        _ => writeln!(out, "ERR unknown command, try HELP"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn setup(test: &str) -> (Canvas, Screenshots, PathBuf) {
        setup_in(test)
    }

    fn setup_in(test: &str) -> (Canvas, Screenshots, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "drydock-control-test-{}-{test}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let shots = Screenshots::new(&dir).unwrap();
        (Canvas::new(4, 3).unwrap(), shots, dir)
    }

    fn run(canvas: &Canvas, shots: &Screenshots, input: &[u8]) -> String {
        run_with(canvas, shots, &Stats::new(0), input)
    }

    fn run_with(canvas: &Canvas, shots: &Screenshots, stats: &Stats, input: &[u8]) -> String {
        let mut out = Vec::new();
        handle(input, &mut out, canvas, shots, stats).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn screenshot_answers_with_the_path_of_a_png() {
        let (canvas, shots, dir) = setup("shot");
        let out = run(&canvas, &shots, b"SCREENSHOT\n");
        let path = out
            .strip_prefix("OK ")
            .and_then(|p| p.strip_suffix('\n'))
            .unwrap();
        let bytes = fs::read(path).unwrap();
        assert!(bytes.starts_with(b"\x89PNG"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn tolerates_whitespace_and_carriage_return() {
        let (canvas, shots, dir) = setup("ws");
        assert!(run(&canvas, &shots, b"  SCREENSHOT \r\n").starts_with("OK /"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn help_empty_and_unknown_lines() {
        let (canvas, shots, dir) = setup("help");
        assert_eq!(run(&canvas, &shots, b"HELP\n"), HELP);
        assert_eq!(run(&canvas, &shots, b"\n\r\n"), "");
        assert_eq!(
            run(&canvas, &shots, b"screenshot\nPX 1 1\n"),
            "ERR unknown command, try HELP\nERR unknown command, try HELP\n"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_screenshot_answers_err_and_keeps_serving() {
        let (canvas, shots, dir) = setup("fail");
        fs::remove_dir_all(&dir).unwrap();
        let out = run(&canvas, &shots, b"SCREENSHOT\nHELP\n");
        let (first, rest) = out.split_once('\n').unwrap();
        assert!(first.starts_with("ERR writing the file: "), "{first}");
        assert_eq!(rest, HELP);
    }

    #[test]
    fn stats_answers_the_latest_report_then_end() {
        let (canvas, shots, dir) = setup("stats");
        let stats = Stats::new(1);
        let connection = stats.connect("peer".into());
        connection.publish(&crate::stats::Counts {
            pixels: 5,
            ..Default::default()
        });
        let report = stats.sample(std::time::Duration::from_secs(1));
        let out = run_with(&canvas, &shots, &stats, b"STATS\n");
        assert_eq!(out, format!("{report}END\n"));
        assert_eq!(out.lines().count(), 4);
        fs::remove_dir_all(dir).unwrap();
    }
}
