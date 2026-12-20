//! Talking to the display beyond streaming pixels: connecting and asking for
//! its size. Used by the captain, which hands the size to the game, and by
//! the sailor. Also the displays as harbour lists them for the captain
//! (ADR 32), and the checks of their names and addresses.

use std::io::{self, BufRead, BufReader, Write};
use std::net::{IpAddr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// A display as harbour lists it for its installation's captain.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listed {
    /// Its name, as on its QR code (`/d/NAME`).
    pub name: String,
    /// Where it takes Pixelflut, `HOST:PORT`, as [`check_address`] takes it.
    pub address: String,
    /// Its title, such as `Foyer im 1. OG`.
    pub title: String,
    /// More about it, plain text; may be empty.
    pub description: String,
}

/// The displays of an installation, oldest first, with its join codes
/// (ADR 45), and the list's version, which changes with any change to
/// either.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listing {
    pub version: String,
    pub displays: Vec<Listed>,
    #[serde(default)]
    pub join: crate::join::JoinCodes,
}

/// How long to wait for the display to answer `SIZE`.
pub const SIZE_TIMEOUT: Duration = Duration::from_secs(5);

/// Lines to skip at most while waiting for the answer to `SIZE` (some
/// displays greet first).
const MAX_SKIPPED_LINES: usize = 100;

/// The most bytes of a line taken from a display, its newline included; the
/// rest of a longer line is read and dropped, so that a display cannot fill
/// the memory with a line that does not end. Answers to `SIZE` and `PX` are
/// far shorter.
pub const MAX_LINE: usize = 64;

/// A line read from a display by [`read_line`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Line {
    /// The connection ended before the line began.
    End,
    /// The line, whole.
    Whole,
    /// The line was longer than [`MAX_LINE`]; its start was kept.
    Cut,
}

/// Reads the next line into `line`, at most [`MAX_LINE`] bytes of it, as
/// text; bytes that are no UTF-8 become replacement characters. `before`
/// is called before each read, to set the timeout or to end the wait with
/// an error once a deadline passed, which also ends a line that trickles
/// in without end.
pub(crate) fn read_line(
    reader: &mut impl BufRead,
    line: &mut String,
    before: &mut dyn FnMut() -> io::Result<()>,
) -> io::Result<Line> {
    line.clear();
    let mut bytes = Vec::new();
    let mut cut = false;
    loop {
        before()?;
        let buffer = match reader.fill_buf() {
            Ok(buffer) => buffer,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if buffer.is_empty() {
            if bytes.is_empty() && !cut {
                return Ok(Line::End);
            }
            break;
        }
        let (take, done) = match buffer.iter().position(|&b| b == b'\n') {
            Some(i) => (i + 1, true),
            None => (buffer.len(), false),
        };
        let room = MAX_LINE - bytes.len();
        cut |= take > room;
        bytes.extend_from_slice(&buffer[..take.min(room)]);
        reader.consume(take);
        if done {
            break;
        }
    }
    *line = String::from_utf8_lossy(&bytes).into_owned();
    Ok(if cut { Line::Cut } else { Line::Whole })
}

/// What sets the read timeout of `stream` to what is left until
/// `deadline`, and fails with `TimedOut` once it passed.
pub(crate) fn until(stream: &TcpStream, deadline: Instant) -> impl FnMut() -> io::Result<()> {
    move || {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        stream.set_read_timeout(Some(left))
    }
}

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
/// [`CONNECT_TIMEOUT`] and [`SIZE_TIMEOUT`]. The host is resolved anew each
/// time; the address that took the connection comes back with the size,
/// for the sailors, who then need no resolver.
pub fn survey(display: &str) -> Result<(SocketAddr, (u32, u32)), SizeError> {
    let mut last = None;
    for addr in display.to_socket_addrs()? {
        match TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
            Ok(mut stream) => return Ok((addr, query_size(&mut stream)?)),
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

/// Checks a display's address, `HOST:PORT`, without resolving it: the host
/// an IPv4 address, an IPv6 address in brackets, but no link-local one,
/// which means nothing without its interface, or a name; the port 1 to
/// 65535.
pub fn check_address(address: &str) -> Result<(), String> {
    let wrong = || {
        format!(
            "address {address:?}: expected HOST:PORT, such as 10.0.0.5:1337, \
             [fd00::5]:1337 or wall.lan:1337"
        )
    };
    let (host, port) = address.rsplit_once(':').ok_or_else(wrong)?;
    // Digits only, no leading zero: 1 to 65535 as written plainly.
    let plain = port.bytes().all(|b| b.is_ascii_digit()) && !port.starts_with('0');
    if !plain || port.parse::<u16>().is_err() {
        return Err(wrong());
    }
    if let Some(inner) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        let ip: Ipv6Addr = inner.parse().map_err(|_| wrong())?;
        if ip.is_unicast_link_local() {
            return Err(format!(
                "address {address:?}: a link-local address means nothing without its interface"
            ));
        }
        return Ok(());
    }
    if host.contains(':') {
        return Err(wrong());
    }
    if host.parse::<IpAddr>().is_ok() {
        return Ok(());
    }
    let label = |l: &str| {
        !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    let name = host.strip_suffix('.').unwrap_or(host);
    // All digits and dots would be a broken IPv4 address, not a name.
    if name.len() <= 253
        && name.split('.').all(label)
        && !name.bytes().all(|b| b.is_ascii_digit() || b == b'.')
    {
        Ok(())
    } else {
        Err(wrong())
    }
}

/// Asks the display for its size over `stream`, waiting at most
/// [`SIZE_TIMEOUT`] for the answer, however it trickles in. The read
/// timeout is set for the question and cleared again afterwards.
pub fn query_size(stream: &mut TcpStream) -> Result<(u32, u32), SizeError> {
    stream.set_read_timeout(Some(SIZE_TIMEOUT))?;
    stream.write_all(b"SIZE\n")?;
    let stream: &TcpStream = stream;
    let mut before = until(stream, Instant::now() + SIZE_TIMEOUT);
    let size = read_size_by(BufReader::new(stream), &mut before);
    stream.set_read_timeout(None)?;
    size
}

/// Reads lines until `SIZE <width> <height>`.
pub fn read_size(reader: impl BufRead) -> Result<(u32, u32), SizeError> {
    read_size_by(reader, &mut || Ok(()))
}

fn read_size_by(
    mut reader: impl BufRead,
    before: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(u32, u32), SizeError> {
    let mut line = String::new();
    for _ in 0..=MAX_SKIPPED_LINES {
        let read = read_line(&mut reader, &mut line, before)?;
        if read == Line::End {
            return Err(SizeError::Closed);
        }
        let Some(rest) = line.trim_end().strip_prefix("SIZE ") else {
            continue;
        };
        if read == Line::Cut {
            return Err(SizeError::Malformed(line.trim_end().to_string()));
        }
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

    /// A display that greets with `greeting`, then sends `endless` over
    /// and over, a piece every `every`, without ever ending the line.
    fn babbler(greeting: &'static str, endless: &'static [u8], every: Duration) -> TcpStream {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.write_all(greeting.as_bytes()).unwrap();
            while stream.write_all(endless).is_ok() {
                std::thread::sleep(every);
            }
        });
        TcpStream::connect(addr).unwrap()
    }

    #[test]
    fn a_long_line_before_the_answer_is_skipped() {
        let long = format!("{}\nSIZE 8 4\n", "Welcome! ".repeat(1000));
        assert_eq!(size(&long).unwrap(), (8, 4));
        let long = format!("SIZE 8 4{}\n", " ".repeat(1000));
        assert!(matches!(size(&long), Err(SizeError::Malformed(_))));
    }

    #[test]
    fn a_line_that_never_ends_gives_up_in_time() {
        // Fast: a great deal of bytes, none of them a newline.
        let started = std::time::Instant::now();
        let mut stream = babbler("", &[b'x'; 64 << 10], Duration::ZERO);
        assert!(query_size(&mut stream).is_err());
        assert!(started.elapsed() < SIZE_TIMEOUT + Duration::from_secs(2));
        // Slow: a byte now and then, each well within the timeout.
        let started = std::time::Instant::now();
        let mut stream = babbler("SIZE", b"1", Duration::from_millis(100));
        assert!(query_size(&mut stream).is_err());
        assert!(started.elapsed() < SIZE_TIMEOUT + Duration::from_secs(2));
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
        assert_eq!(survey(&addr).unwrap(), (addr.parse().unwrap(), (640, 360)));
        // Nobody there.
        let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = gone.local_addr().unwrap().to_string();
        drop(gone);
        assert!(matches!(survey(&addr), Err(SizeError::Io(_))));
    }

    #[test]
    fn display_addresses() {
        for good in [
            "10.0.0.5:1337",
            "[fd00::5]:1337",
            "[2001:db8::1]:1",
            "wall:1337",
            "wall.lan:65535",
            "wall.lan.:1337",
            "pf-1.example.org:1234",
        ] {
            assert!(check_address(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "10.0.0.5",
            "10.0.0.5:",
            "10.0.0.5:0",
            "10.0.0.5:65536",
            "10.0.0.5:+1",
            "10.0.0.5:01",
            ":1337",
            "fd00::5:1337",
            "[fd00::5]",
            "[fe80::1]:1337",
            "[fe80::1%eth0]:1337",
            "[10.0.0.5]:1337",
            "300.0.0.5:1337",
            "wall_1:1337",
            "-wall:1337",
            "wall..lan:1337",
            "wall lan:1337",
            "http://wall:1337",
        ] {
            assert!(check_address(bad).is_err(), "{bad}");
        }
        assert!(
            check_address("[fe80::1]:1")
                .unwrap_err()
                .contains("link-local")
        );
    }

    #[test]
    fn gives_up_after_too_many_other_lines() {
        let input = "noise\n".repeat(MAX_SKIPPED_LINES + 1) + "SIZE 1 1\n";
        assert!(matches!(size(&input), Err(SizeError::NoAnswer)));
    }
}
