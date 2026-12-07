//! Talking to the display beyond streaming pixels: connecting and asking for
//! its size. Used by the captain, which hands the size to the game, and by
//! the sailor.

use std::io::{self, BufRead, BufReader, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

/// How long to wait for the display to answer `SIZE`.
pub const SIZE_TIMEOUT: Duration = Duration::from_secs(5);

/// Lines to skip at most while waiting for the answer to `SIZE` (some
/// displays greet first).
const MAX_SKIPPED_LINES: usize = 100;

#[derive(Debug, thiserror::Error)]
pub enum SizeError {
    #[error("talking to the display")]
    Io(#[from] io::Error),
    #[error("the display closed the connection before answering SIZE")]
    Closed,
    #[error("the display did not answer SIZE")]
    NoAnswer,
    #[error("the display answered SIZE with '{0}'")]
    Malformed(String),
}

/// Opens a connection to the display, trying every address the name
/// resolves to.
pub fn connect(display: &str) -> io::Result<TcpStream> {
    let mut last = None;
    for addr in display.to_socket_addrs()? {
        match TcpStream::connect(addr) {
            Ok(stream) => return Ok(stream),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no address")))
}

/// How long to wait for the display to take a connection in [`survey`].
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// Connects to the display, asks for its size and hangs up; gives up after
/// [`CONNECT_TIMEOUT`] and [`SIZE_TIMEOUT`].
pub fn survey(display: &str) -> Result<(u32, u32), SizeError> {
    let mut last = None;
    for addr in display.to_socket_addrs()? {
        match TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
            Ok(mut stream) => return query_size(&mut stream),
            Err(e) => last = Some(e),
        }
    }
    Err(last
        .unwrap_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no address"))
        .into())
}

/// Checks a display's name: it goes into URLs and command lines.
pub fn check_name(name: &str) -> Result<(), String> {
    let fits = !name.is_empty()
        && name.len() <= 32
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if fits {
        Ok(())
    } else {
        Err(format!(
            "display name {name:?}: lower-case letters, digits and -, 1 to 32 of them"
        ))
    }
}

/// Asks the display for its size over `stream`. The read timeout is set for
/// the question and cleared again afterwards.
pub fn query_size(stream: &mut TcpStream) -> Result<(u32, u32), SizeError> {
    stream.set_read_timeout(Some(SIZE_TIMEOUT))?;
    stream.write_all(b"SIZE\n")?;
    let size = read_size(BufReader::new(&*stream));
    stream.set_read_timeout(None)?;
    size
}

/// Reads lines until `SIZE <width> <height>`.
pub fn read_size(mut reader: impl BufRead) -> Result<(u32, u32), SizeError> {
    let mut line = String::new();
    for _ in 0..=MAX_SKIPPED_LINES {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return Err(SizeError::Closed);
        }
        let Some(rest) = line.trim_end().strip_prefix("SIZE ") else {
            continue;
        };
        let mut numbers = rest.split_whitespace().map(str::parse::<u32>);
        return match (numbers.next(), numbers.next(), numbers.next()) {
            (Some(Ok(w)), Some(Ok(h)), None) if w > 0 && h > 0 => Ok((w, h)),
            _ => Err(SizeError::Malformed(line.trim_end().to_string())),
        };
    }
    Err(SizeError::NoAnswer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(input: &str) -> Result<(u32, u32), SizeError> {
        read_size(input.as_bytes())
    }

    #[test]
    fn reads_the_size() {
        assert_eq!(size("SIZE 1920 1080\n").unwrap(), (1920, 1080));
        assert_eq!(size("SIZE 64 32\r\n").unwrap(), (64, 32));
    }

    #[test]
    fn skips_lines_before_the_answer() {
        assert_eq!(size("Welcome!\n\nSIZE 8 4\n").unwrap(), (8, 4));
    }

    #[test]
    fn malformed_answers() {
        for bad in [
            "SIZE 8\n",
            "SIZE 8 4 2\n",
            "SIZE a b\n",
            "SIZE 0 4\n",
            "SIZE -1 4\n",
        ] {
            assert!(matches!(size(bad), Err(SizeError::Malformed(_))), "{bad:?}");
        }
    }

    #[test]
    fn closed_before_answer() {
        assert!(matches!(size(""), Err(SizeError::Closed)));
        assert!(matches!(size("hello\n"), Err(SizeError::Closed)));
    }

    #[test]
    fn display_names() {
        assert!(check_name("a").is_ok());
        assert!(check_name("hall-2").is_ok());
        assert!(check_name(&"a".repeat(32)).is_ok());
        assert!(check_name("").is_err());
        assert!(check_name(&"a".repeat(33)).is_err());
        assert!(check_name("Wall").is_err());
        assert!(check_name("a/b").is_err());
        assert!(check_name("a b").is_err());
        assert!(check_name("a,b").is_err());
    }

    #[test]
    fn surveys_a_display() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            assert_eq!(line, "SIZE\n");
            stream.write_all(b"SIZE 640 360\n").unwrap();
        });
        assert_eq!(survey(&addr).unwrap(), (640, 360));
        // Nobody there.
        let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = gone.local_addr().unwrap().to_string();
        drop(gone);
        assert!(matches!(survey(&addr), Err(SizeError::Io(_))));
    }

    #[test]
    fn gives_up_after_too_many_other_lines() {
        let input = "noise\n".repeat(MAX_SKIPPED_LINES + 1) + "SIZE 1 1\n";
        assert!(matches!(size(&input), Err(SizeError::NoAnswer)));
    }
}
