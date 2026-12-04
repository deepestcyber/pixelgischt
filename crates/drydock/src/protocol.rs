//! The plain-text Pixelflut protocol: parsing request lines and splitting a
//! byte stream into lines.
//!
//! This is the hot path of drydock: nothing here allocates per line.

use crate::canvas::Color;

/// Longest accepted line, without the line break. Longer lines are dropped.
pub const MAX_LINE: usize = 256;

pub const HELP: &str = "\
drydock: simulated Pixelflut display
PX <x> <y> <rrggbb>  set a pixel
PX <x> <y>           read a pixel, answered with PX <x> <y> <rrggbb>
SIZE                 answered with SIZE <width> <height>
HELP                 this text
";

/// One request line from a client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Set { x: u32, y: u32, color: Color },
    Get { x: u32, y: u32 },
    Size,
    Help,
}

/// Why a line was not a valid request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
    #[error("empty line")]
    Empty,
    #[error("unknown command")]
    UnknownCommand,
    #[error("wrong number of arguments")]
    ArgumentCount,
    #[error("invalid coordinate")]
    BadCoordinate,
    #[error("invalid colour")]
    BadColor,
}

/// Parses one line, without its line break. A trailing `\r` is ignored, and
/// fields may be separated by any run of spaces or tabs.
pub fn parse(line: &[u8]) -> Result<Request, ParseError> {
    let mut fields = line
        .split(|b| *b == b' ' || *b == b'\t' || *b == b'\r')
        .filter(|f| !f.is_empty());
    let command = fields.next().ok_or(ParseError::Empty)?;
    let args = [fields.next(), fields.next(), fields.next()];
    if fields.next().is_some() {
        return Err(ParseError::ArgumentCount);
    }
    match (command, args) {
        (b"PX", [Some(x), Some(y), color]) => {
            let x = parse_coordinate(x)?;
            let y = parse_coordinate(y)?;
            match color {
                Some(color) => Ok(Request::Set {
                    x,
                    y,
                    color: parse_color(color)?,
                }),
                None => Ok(Request::Get { x, y }),
            }
        }
        (b"SIZE", [None, None, None]) => Ok(Request::Size),
        (b"HELP", [None, None, None]) => Ok(Request::Help),
        (b"PX" | b"SIZE" | b"HELP", _) => Err(ParseError::ArgumentCount),
        _ => Err(ParseError::UnknownCommand),
    }
}

fn parse_coordinate(field: &[u8]) -> Result<u32, ParseError> {
    let mut value: u32 = 0;
    for &b in field {
        let digit = match b {
            b'0'..=b'9' => u32::from(b - b'0'),
            _ => return Err(ParseError::BadCoordinate),
        };
        value = value
            .checked_mul(10)
            .and_then(|v| v.checked_add(digit))
            .ok_or(ParseError::BadCoordinate)?;
    }
    Ok(value)
}

fn parse_color(field: &[u8]) -> Result<Color, ParseError> {
    if field.len() != 6 {
        return Err(ParseError::BadColor);
    }
    let mut value: u32 = 0;
    for &b in field {
        let digit = match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            b'A'..=b'F' => b - b'A' + 10,
            _ => return Err(ParseError::BadColor),
        };
        value = (value << 4) | u32::from(digit);
    }
    Ok(Color::from_u32(value))
}

/// Splits a byte stream, fed in chunks of any size, into lines.
///
/// Lines end with `\n`. A line longer than [`MAX_LINE`] is dropped as a whole,
/// up to its line break. Only a line that spans chunks is copied; all others
/// are handed out straight from the chunk.
#[derive(Debug, Default)]
pub struct LineSplitter {
    partial: Vec<u8>,
    dropping: bool,
}

impl LineSplitter {
    pub fn new() -> LineSplitter {
        LineSplitter {
            partial: Vec::with_capacity(MAX_LINE),
            dropping: false,
        }
    }

    /// Feeds a chunk and calls `on_line` for every line it completes, in
    /// order. Returns how many overlong lines were dropped.
    pub fn feed(&mut self, chunk: &[u8], mut on_line: impl FnMut(&[u8])) -> usize {
        let mut dropped = 0;
        let mut rest = chunk;
        while let Some(end) = rest.iter().position(|b| *b == b'\n') {
            let piece = &rest[..end];
            rest = &rest[end + 1..];
            if self.dropping {
                self.dropping = false;
                dropped += 1;
            } else if self.partial.is_empty() {
                if piece.len() <= MAX_LINE {
                    on_line(piece);
                } else {
                    dropped += 1;
                }
            } else if self.partial.len() + piece.len() <= MAX_LINE {
                self.partial.extend_from_slice(piece);
                on_line(&self.partial);
                self.partial.clear();
            } else {
                self.partial.clear();
                dropped += 1;
            }
        }
        if !self.dropping {
            if self.partial.len() + rest.len() <= MAX_LINE {
                self.partial.extend_from_slice(rest);
            } else {
                self.partial.clear();
                self.dropping = true;
            }
        }
        dropped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(x: u32, y: u32, rgb: u32) -> Result<Request, ParseError> {
        Ok(Request::Set {
            x,
            y,
            color: Color::from_u32(rgb),
        })
    }

    #[test]
    fn parses_set() {
        assert_eq!(parse(b"PX 12 34 ff8000"), set(12, 34, 0xff8000));
        assert_eq!(parse(b"PX 0 0 000000"), set(0, 0, 0));
    }

    #[test]
    fn colour_is_case_insensitive() {
        assert_eq!(parse(b"PX 1 2 AbCdEf"), set(1, 2, 0xabcdef));
    }

    #[test]
    fn parses_get_size_help() {
        assert_eq!(parse(b"PX 5 6"), Ok(Request::Get { x: 5, y: 6 }));
        assert_eq!(parse(b"SIZE"), Ok(Request::Size));
        assert_eq!(parse(b"HELP"), Ok(Request::Help));
    }

    #[test]
    fn tolerates_extra_whitespace_and_carriage_return() {
        assert_eq!(parse(b"  PX\t1  2   ff0000 \r"), set(1, 2, 0xff0000));
        assert_eq!(parse(b"SIZE\r"), Ok(Request::Size));
    }

    #[test]
    fn empty_lines() {
        assert_eq!(parse(b""), Err(ParseError::Empty));
        assert_eq!(parse(b"  \r"), Err(ParseError::Empty));
    }

    #[test]
    fn unknown_commands() {
        for line in [&b"px 1 2 ff0000"[..], b"PIXEL 1 2", b"OFFSET 1 2", b"\xff"] {
            assert_eq!(parse(line), Err(ParseError::UnknownCommand), "{line:?}");
        }
    }

    #[test]
    fn wrong_argument_counts() {
        for line in [
            &b"PX"[..],
            b"PX 1",
            b"PX 1 2 ff0000 extra",
            b"SIZE 1",
            b"HELP me",
        ] {
            assert_eq!(parse(line), Err(ParseError::ArgumentCount), "{line:?}");
        }
    }

    #[test]
    fn bad_coordinates() {
        for line in [
            &b"PX -1 0 ff0000"[..],
            b"PX 1.5 0 ff0000",
            b"PX 0 x",
            b"PX 4294967296 0 ff0000",
            b"PX +1 0",
        ] {
            assert_eq!(parse(line), Err(ParseError::BadCoordinate), "{line:?}");
        }
    }

    #[test]
    fn largest_coordinate_parses() {
        assert_eq!(
            parse(b"PX 4294967295 0"),
            Ok(Request::Get { x: u32::MAX, y: 0 })
        );
    }

    #[test]
    fn bad_colours() {
        // `rrggbbaa` (alpha) is not supported, see the plan's open questions.
        for line in [
            &b"PX 0 0 ff00"[..],
            b"PX 0 0 ff00000",
            b"PX 0 0 ff000080",
            b"PX 0 0 gg0000",
            b"PX 0 0 #f0000",
        ] {
            assert_eq!(parse(line), Err(ParseError::BadColor), "{line:?}");
        }
    }

    fn split(splitter: &mut LineSplitter, chunk: &[u8]) -> (Vec<Vec<u8>>, usize) {
        let mut lines = Vec::new();
        let dropped = splitter.feed(chunk, |l| lines.push(l.to_vec()));
        (lines, dropped)
    }

    #[test]
    fn splits_lines_within_one_chunk() {
        let mut s = LineSplitter::new();
        let (lines, dropped) = split(&mut s, b"a\nbb\n\nccc\n");
        assert_eq!(lines, [&b"a"[..], b"bb", b"", b"ccc"]);
        assert_eq!(dropped, 0);
    }

    #[test]
    fn keeps_an_unfinished_line_for_the_next_chunk() {
        let mut s = LineSplitter::new();
        assert_eq!(split(&mut s, b"PX 1 ").0, Vec::<Vec<u8>>::new());
        assert_eq!(split(&mut s, b"2 ff").0, Vec::<Vec<u8>>::new());
        assert_eq!(split(&mut s, b"0000\nSI").0, [b"PX 1 2 ff0000"]);
        assert_eq!(split(&mut s, b"ZE\n").0, [b"SIZE"]);
    }

    #[test]
    fn byte_by_byte_gives_the_same_lines() {
        let input = b"PX 1 2 ff0000\nSIZE\nHELP\n";
        let mut s = LineSplitter::new();
        let mut lines = Vec::new();
        for b in input {
            s.feed(std::slice::from_ref(b), |l| lines.push(l.to_vec()));
        }
        assert_eq!(lines, [&b"PX 1 2 ff0000"[..], b"SIZE", b"HELP"]);
    }

    #[test]
    fn line_of_max_length_passes() {
        let mut s = LineSplitter::new();
        let mut input = vec![b'x'; MAX_LINE];
        input.push(b'\n');
        let (lines, dropped) = split(&mut s, &input);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].len(), MAX_LINE);
        assert_eq!(dropped, 0);
    }

    #[test]
    fn overlong_line_in_one_chunk_is_dropped() {
        let mut s = LineSplitter::new();
        let mut input = vec![b'x'; MAX_LINE + 1];
        input.extend_from_slice(b"\nSIZE\n");
        let (lines, dropped) = split(&mut s, &input);
        assert_eq!(lines, [b"SIZE"]);
        assert_eq!(dropped, 1);
    }

    #[test]
    fn overlong_line_across_chunks_is_dropped_up_to_its_break() {
        let mut s = LineSplitter::new();
        let (lines, dropped) = split(&mut s, &vec![b'x'; MAX_LINE - 1]);
        assert!(lines.is_empty());
        assert_eq!(dropped, 0);
        // Pushes the partial line over the limit.
        assert!(split(&mut s, b"xx").0.is_empty());
        // Still the same line: dropped, not handed out.
        assert!(split(&mut s, &vec![b'y'; 1000]).0.is_empty());
        let (lines, dropped) = split(&mut s, b"yyy\nSIZE\n");
        assert_eq!(lines, [b"SIZE"]);
        assert_eq!(dropped, 1);
    }

    #[test]
    fn partial_line_completed_beyond_the_limit_is_dropped() {
        let mut s = LineSplitter::new();
        split(&mut s, &vec![b'x'; MAX_LINE]);
        let (lines, dropped) = split(&mut s, b"x\nHELP\n");
        assert_eq!(lines, [b"HELP"]);
        assert_eq!(dropped, 1);
    }
}
