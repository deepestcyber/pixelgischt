//! The protocol between captain and sailors, version [`PROTOCOL`]: the
//! messages, and how they travel as frames.
//!
//! Specified in `docs/protocol.md`; format and reasoning in ADR 9. Every
//! message is a frame: a 4-byte little-endian length, then the message in
//! postcard. The order of the variants and their fields is the wire format:
//! new ones go at the end.

use std::io::{self, Read, Write};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::Color;
use crate::image::{Image, ImageError};

/// The newest protocol version, the one a sailor of this release speaks.
/// A captain speaks older ones too (ADR 39).
pub const PROTOCOL: u32 = 1;

/// The software version of this release, which a sailor names in its
/// `Hello`.
pub const SOFTWARE: &str = env!("CARGO_PKG_VERSION");

/// The longest software version a sailor may name, in characters.
pub const MAX_SOFTWARE: usize = 32;

/// The largest frame, in bytes: room for an image the size of a large
/// display.
pub const MAX_FRAME: usize = 64 << 20;

/// The largest frame a sailor sends, in bytes: its reports are all small,
/// so that a captain need not take more from anyone who connects.
pub const MAX_REPORT: usize = 4 << 10;

/// How often a sailor sends [`Report::Ping`], at the least.
pub const PING_INTERVAL: Duration = Duration::from_secs(1);

/// Silence after which the other side counts as gone.
pub const SILENCE: Duration = Duration::from_secs(3);

/// How often a sailor sends [`Report::Tally`] (ADR 21).
pub const TALLY_INTERVAL: Duration = Duration::from_secs(2);

/// The longest name of a sailor, in characters.
pub const MAX_SAILOR_NAME: usize = 24;

/// Checks a sailor's software version: printable ASCII without spaces, 1
/// to [`MAX_SOFTWARE`] characters. It is shown in public (ADR 39).
pub fn check_software(software: &str) -> Result<(), String> {
    let fits = !software.is_empty()
        && software.len() <= MAX_SOFTWARE
        && software.bytes().all(|b| b.is_ascii_graphic());
    if fits {
        Ok(())
    } else {
        Err(format!(
            "software version {software:?}: printable ASCII without spaces, \
             1 to {MAX_SOFTWARE} characters"
        ))
    }
}

/// Checks a sailor's name: ASCII letters, digits, `-`, `_` and `.`, 1 to
/// [`MAX_SAILOR_NAME`] of them. Names are shown in public (ADR 21).
pub fn check_sailor_name(name: &str) -> Result<(), String> {
    let fits = !name.is_empty()
        && name.len() <= MAX_SAILOR_NAME
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    if fits {
        Ok(())
    } else {
        Err(format!(
            "sailor name {name:?}: letters, digits, -, _ and ., 1 to {MAX_SAILOR_NAME} of them"
        ))
    }
}

/// Checks a sailor's gang (ADR 43): empty for none, else as a sailor's
/// name.
pub fn check_gang(gang: &str) -> Result<(), String> {
    if gang.is_empty() {
        return Ok(());
    }
    check_sailor_name(gang).map_err(|_| {
        format!("gang {gang:?}: letters, digits, -, _ and ., 1 to {MAX_SAILOR_NAME} of them")
    })
}

/// A map cell without a tile.
pub const NO_TILE: u16 = u16::MAX;

/// The colour at display pixel `x`, `y` of a map of `columns` × `rows`
/// `cells` with the tile set `tiles`: of the tile there, `None` where there
/// is no tile, the tile is transparent or the pixel lies off the map.
pub fn tile_at(
    columns: u32,
    rows: u32,
    cells: &[u16],
    tiles: &[Image],
    x: i64,
    y: i64,
) -> Option<Color> {
    let first = tiles.first()?;
    let (width, height) = (i64::from(first.width()), i64::from(first.height()));
    if x < 0 || y < 0 {
        return None;
    }
    let (column, row) = (x / width, y / height);
    if column >= i64::from(columns) || row >= i64::from(rows) {
        return None;
    }
    let tile = *cells.get((row * i64::from(columns) + column) as usize)?;
    let frame = tiles.get(usize::from(tile))?;
    // Within the tile: both below its size, which fits u32.
    frame.get((x % width) as u32, (y % height) as u32)
}

/// The most cells a map has (ADR 26): a display of 1920×1080 at 2 pixels
/// a tile, and some.
pub const MAX_CELLS: usize = 1 << 20;

/// From sailor to captain.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Report {
    /// The first message, in this form for every protocol version
    /// (ADR 39): the one protocol version the sailor speaks, its seed,
    /// `name` as [`check_sailor_name`] wants it, `software` as
    /// [`check_software`] wants it, and `gang` as [`check_gang`] wants it,
    /// empty for none (ADR 43).
    Hello {
        protocol: u32,
        seed: u64,
        name: String,
        software: String,
        gang: String,
    },
    /// Asks for the time; `sent` is the sailor's own clock.
    Ping { sent: u64 },
    /// The `PX` lines and bytes the sailor wrote to the display since it
    /// logged in, every [`TALLY_INTERVAL`].
    Tally { pixels: u64, bytes: u64 },
    /// What the sailor measured since its last tally, sent with each
    /// (ADR 34). Last of the reports, so that a sailor without it still
    /// logs in.
    Watch(Watch),
}

/// Whether a sailor keeps up (ADR 34), over the time since its last tally.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Watch {
    /// Batches carried out.
    pub batches: u32,
    /// How late they were carried out, by the captain's clock, in
    /// milliseconds: median and largest; 0 without batches.
    pub late_median: f32,
    pub late_max: f32,
    /// How long a round of its broadsides takes at the rate it wrote, in
    /// milliseconds: how long until a pixel comes again; none when it wrote
    /// nothing.
    pub round: Option<f32>,
}

/// From captain to sailor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Order {
    Welcome {
        display: String,
        width: u32,
        height: u32,
    },
    Refused {
        reason: String,
    },
    Pong {
        sent: u64,
        time: u64,
    },
    /// `frames` frames of `width` × `height`, each row by row, RGBA.
    Image {
        id: u32,
        width: u32,
        height: u32,
        frames: u32,
        pixels: Vec<u8>,
    },
    Forget {
        id: u32,
    },
    /// `dark`: part of the world, seen where lanterns light it (ADR 26);
    /// else drawn whole.
    Place {
        sprite: u32,
        image: u32,
        frame: u32,
        layer: u16,
        x: i32,
        y: i32,
        vx: f32,
        vy: f32,
        t: u64,
        dark: bool,
    },
    Move {
        sprite: u32,
        x: i32,
        y: i32,
        vx: f32,
        vy: f32,
        t: u64,
    },
    Frame {
        sprite: u32,
        frame: u32,
    },
    Animate {
        sprite: u32,
        t: u64,
        fps: f32,
        end: End,
    },
    Expire {
        sprite: u32,
        t: u64,
    },
    Remove {
        sprite: u32,
    },
    /// Ends batch `n`.
    Tick {
        n: u64,
        t: u64,
    },
    /// Removes every sprite and forgets every image, as when a game ends.
    Clear,
    /// The crew moves to another display, between games: the sailor leaves
    /// the old one and logs in again, to draw on the new one.
    Moved {
        display: String,
        width: u32,
        height: u32,
    },
    /// Lays the map (ADR 26): `columns` × `rows` cells from the display's
    /// top left, each the size of a frame of image `image`, the tile set.
    /// `cells` row by row, each a frame of it or [`NO_TILE`]. Replaces a
    /// map laid before.
    Map {
        image: u32,
        columns: u32,
        rows: u32,
        cells: Vec<u16>,
    },
    /// Sets one cell of the map to a frame of its tile set, or [`NO_TILE`].
    Tile {
        column: u32,
        row: u32,
        tile: u16,
    },
    /// Lights the world (ADR 26), or replaces lantern `lantern` whole: from
    /// `x`, `y` at time `t`, moving at `vx`, `vy`; following sprite
    /// `follow` instead, if given, `x`, `y` then its place relative to the
    /// sprite's top left, without velocity. `spread` in pixels, greater
    /// than 0; `strength` the copies per round of a pixel right at it, at
    /// least 0.
    Lantern {
        lantern: u32,
        x: i32,
        y: i32,
        vx: f32,
        vy: f32,
        t: u64,
        spread: f32,
        strength: f32,
        follow: Option<u32>,
    },
    /// Lantern `lantern` goes out.
    Douse {
        lantern: u32,
    },
    /// Image `id` of one frame of `width` × `height`, every pixel
    /// `colour` (`0xRRGGBB`), as if an [`Order::Image`] had carried it:
    /// a large plain area in a few bytes, such as a sounding's rectangle
    /// (ADR 36).
    Fill {
        id: u32,
        width: u32,
        height: u32,
        colour: u32,
    },
    /// The sprite is dropped at time `t` (ADR 41): drawn once more, whole,
    /// where it is then, and left on the display without a wake. A dark
    /// sprite goes as with `Remove`.
    Drop {
        sprite: u32,
        t: u64,
    },
}

/// What happens when an animation reaches its last frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum End {
    /// The sprite goes.
    Remove,
    /// Starts over.
    Loop,
    /// Stays on the last frame.
    Hold,
    /// The sprite is dropped on its last frame (ADR 41), as with
    /// [`Order::Drop`] then.
    Drop,
}

#[derive(Debug, thiserror::Error)]
pub enum ProtocolError {
    #[error("connection: {0}")]
    Io(#[from] io::Error),
    #[error("the connection ended in the middle of a frame")]
    Truncated,
    #[error("a frame of {0} bytes is over the limit")]
    TooLarge(usize),
    #[error("a frame does not decode: {0}")]
    Decode(postcard::Error),
    #[error("a frame has {0} bytes left over after its message")]
    LeftOver(usize),
    #[error("a message does not encode: {0}")]
    Encode(postcard::Error),
    #[error("an image has frames of different sizes")]
    FrameSizes,
    #[error("an image's pixels do not fit its size: {0}")]
    Image(#[from] ImageError),
}

/// Writes `message` as one frame.
pub fn write_frame<M: Serialize>(out: &mut impl Write, message: &M) -> Result<(), ProtocolError> {
    let bytes = postcard::to_stdvec(message).map_err(ProtocolError::Encode)?;
    write_raw(out, &bytes)
}

/// Writes `bytes`, an encoded message, as one frame.
pub fn write_raw(out: &mut impl Write, bytes: &[u8]) -> Result<(), ProtocolError> {
    if bytes.len() > MAX_FRAME {
        return Err(ProtocolError::TooLarge(bytes.len()));
    }
    let len = u32::try_from(bytes.len()).expect("MAX_FRAME fits u32");
    out.write_all(&len.to_le_bytes())?;
    out.write_all(bytes)?;
    Ok(())
}

/// Reads one frame. `None` when the connection ended between frames.
pub fn read_frame<M: DeserializeOwned>(input: &mut impl Read) -> Result<Option<M>, ProtocolError> {
    read_frame_within(input, MAX_FRAME)
}

/// Reads one frame of at most `max` bytes; a larger one is refused before
/// its bytes are taken. `None` when the connection ended between frames.
pub fn read_frame_within<M: DeserializeOwned>(
    input: &mut impl Read,
    max: usize,
) -> Result<Option<M>, ProtocolError> {
    read_raw_within(input, max)?
        .map(|bytes| decode(&bytes))
        .transpose()
}

/// Reads one frame without decoding it: the encoded message. `None` when the
/// connection ended between frames.
pub fn read_raw(input: &mut impl Read) -> Result<Option<Vec<u8>>, ProtocolError> {
    read_raw_within(input, MAX_FRAME)
}

/// The same, for a frame of at most `max` bytes.
pub fn read_raw_within(
    input: &mut impl Read,
    max: usize,
) -> Result<Option<Vec<u8>>, ProtocolError> {
    let mut header = [0; 4];
    let mut filled = 0;
    while filled < header.len() {
        match input.read(&mut header[filled..]) {
            Ok(0) if filled == 0 => return Ok(None),
            // Windows tells a peer that closed with data unread so, where
            // Linux reads the end: between frames, the same.
            Err(e)
                if filled == 0
                    && matches!(
                        e.kind(),
                        io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted
                    ) =>
            {
                return Ok(None);
            }
            Ok(0) => return Err(ProtocolError::Truncated),
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.into()),
        }
    }
    let len = u32::from_le_bytes(header) as usize;
    if len > max.min(MAX_FRAME) {
        return Err(ProtocolError::TooLarge(len));
    }
    let mut bytes = vec![0; len];
    input.read_exact(&mut bytes).map_err(|e| match e.kind() {
        io::ErrorKind::UnexpectedEof => ProtocolError::Truncated,
        _ => ProtocolError::Io(e),
    })?;
    Ok(Some(bytes))
}

/// Decodes the message in a frame, as [`read_raw`] returns it.
pub fn decode<M: DeserializeOwned>(bytes: &[u8]) -> Result<M, ProtocolError> {
    let (message, rest) = postcard::take_from_bytes(bytes).map_err(ProtocolError::Decode)?;
    if !rest.is_empty() {
        return Err(ProtocolError::LeftOver(rest.len()));
    }
    Ok(message)
}

impl Order {
    /// An [`Order::Image`] carrying `frames`, which must all be the same
    /// size.
    ///
    /// # Panics
    ///
    /// If `frames` is empty.
    pub fn image(id: u32, frames: &[Image]) -> Result<Order, ProtocolError> {
        let first = frames.first().expect("an image has at least one frame");
        let (width, height) = (first.width(), first.height());
        if frames
            .iter()
            .any(|f| f.width() != width || f.height() != height)
        {
            return Err(ProtocolError::FrameSizes);
        }
        Ok(Order::Image {
            id,
            width,
            height,
            frames: u32::try_from(frames.len()).map_err(|_| ProtocolError::FrameSizes)?,
            pixels: frames.iter().flat_map(Image::to_rgba).collect(),
        })
    }
}

/// The frame an [`Order::Fill`] stands for; no larger than an
/// [`Order::Image`] of one frame could be.
pub fn fill(width: u32, height: u32, colour: u32) -> Result<Image, ProtocolError> {
    let area = fill_area(width, height)?;
    Ok(Image::new(
        width,
        height,
        vec![Some(Color::from_u32(colour)); area],
    )?)
}

/// The pixels of a fill of `width` × `height`, if it may be.
fn fill_area(width: u32, height: u32) -> Result<usize, ProtocolError> {
    if width == 0 || height == 0 {
        return Err(ImageError::Empty.into());
    }
    (width as usize)
        .checked_mul(height as usize)
        .filter(|&area| area.checked_mul(4).is_some_and(|size| size <= MAX_FRAME))
        .ok_or(ProtocolError::TooLarge(usize::MAX))
}

/// The frames an [`Order::Image`] carries.
pub fn frames(
    width: u32,
    height: u32,
    frames: u32,
    pixels: &[u8],
) -> Result<Vec<Image>, ProtocolError> {
    if width == 0 || height == 0 || frames == 0 {
        return Err(ImageError::Empty.into());
    }
    let size = (width as usize)
        .checked_mul(height as usize)
        .and_then(|area| area.checked_mul(4));
    let expected = size.and_then(|size| size.checked_mul(frames as usize));
    let (Some(size), Some(expected)) = (size, expected) else {
        return Err(ProtocolError::TooLarge(usize::MAX));
    };
    if pixels.len() != expected {
        return Err(ImageError::Length {
            expected,
            actual: pixels.len(),
        }
        .into());
    }
    pixels
        .chunks(size)
        .map(|rgba| Image::from_rgba(width, height, rgba).map_err(ProtocolError::from))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::test_pattern;

    fn round_trip<M: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(message: M) {
        let mut wire = Vec::new();
        write_frame(&mut wire, &message).unwrap();
        let len = u32::from_le_bytes(wire[..4].try_into().unwrap()) as usize;
        assert_eq!(len, wire.len() - 4);
        let mut input = &wire[..];
        assert_eq!(read_frame::<M>(&mut input).unwrap(), Some(message));
        assert!(input.is_empty());
    }

    fn every_order() -> Vec<Order> {
        vec![
            Order::Clear,
            Order::Moved {
                display: "hall.example:1234".into(),
                width: 640,
                height: 360,
            },
            Order::Welcome {
                display: "wall.example:1337".into(),
                width: 1920,
                height: 1080,
            },
            Order::Refused {
                reason: "version 2 is not spoken".into(),
            },
            Order::Pong {
                sent: 17,
                time: u64::MAX,
            },
            Order::image(7, &[test_pattern(3, 2), test_pattern(3, 2)]).unwrap(),
            Order::Forget { id: 7 },
            Order::Place {
                sprite: 1,
                image: 7,
                frame: 1,
                layer: 3,
                x: -20,
                y: 1079,
                vx: -12.5,
                vy: 0.25,
                t: 1_000_000,
                dark: false,
            },
            Order::Move {
                sprite: 1,
                x: 5,
                y: 6,
                vx: 0.0,
                vy: 100.0,
                t: 2,
            },
            Order::Frame {
                sprite: 1,
                frame: 0,
            },
            Order::Animate {
                sprite: 1,
                t: 3,
                fps: 12.0,
                end: End::Loop,
            },
            Order::Expire { sprite: 1, t: 4 },
            Order::Remove { sprite: 1 },
            Order::Tick { n: 9, t: 5 },
            Order::Map {
                image: 7,
                columns: 3,
                rows: 2,
                cells: vec![0, 1, NO_TILE, 1, 0, 0],
            },
            Order::Tile {
                column: 2,
                row: 1,
                tile: NO_TILE,
            },
            Order::Lantern {
                lantern: 2,
                x: -3,
                y: 40,
                vx: 0.5,
                vy: 0.0,
                t: 7,
                spread: 30.0,
                strength: 4.0,
                follow: Some(1),
            },
            Order::Douse { lantern: 2 },
            Order::Drop { sprite: 1, t: 6 },
        ]
    }

    #[test]
    fn every_message_survives_a_round_trip() {
        for order in every_order() {
            round_trip(order);
        }
        for end in [End::Remove, End::Loop, End::Hold, End::Drop] {
            round_trip(end);
        }
        round_trip(Report::Hello {
            protocol: PROTOCOL,
            seed: u64::MAX,
            name: "deck-7".into(),
            software: SOFTWARE.into(),
            gang: "galley".into(),
        });
        round_trip(Report::Ping { sent: 0 });
        round_trip(Report::Tally {
            pixels: 1 << 40,
            bytes: u64::MAX,
        });
        round_trip(Report::Watch(Watch {
            batches: 50,
            late_median: 3.5,
            late_max: 120.25,
            round: Some(840.0),
        }));
        round_trip(Report::Watch(Watch::default()));
    }

    #[test]
    fn sailor_names_are_short_and_plain() {
        for name in ["a", "Deck-7", "x_y.z", &"n".repeat(MAX_SAILOR_NAME)] {
            assert_eq!(check_sailor_name(name), Ok(()), "{name}");
        }
        for name in [
            "",
            "two words",
            "<b>",
            "ümlaut",
            "tab\t",
            &"n".repeat(MAX_SAILOR_NAME + 1),
        ] {
            assert!(check_sailor_name(name).is_err(), "{name:?}");
        }
    }

    #[test]
    fn a_gang_is_named_as_a_sailor_or_empty_for_none() {
        for gang in ["", "galley", "Deck-7", &"n".repeat(MAX_SAILOR_NAME)] {
            assert_eq!(check_gang(gang), Ok(()), "{gang}");
        }
        for gang in ["two words", "<b>", &"n".repeat(MAX_SAILOR_NAME + 1)] {
            let error = check_gang(gang).unwrap_err();
            assert!(error.starts_with("gang "), "{error}");
        }
    }

    #[test]
    fn software_versions_are_short_and_plain() {
        let longest = "1".repeat(MAX_SOFTWARE);
        for software in ["0.1.0", "1.2.3-rc.1+g1a2b3c", SOFTWARE, &longest] {
            assert_eq!(check_software(software), Ok(()), "{software}");
        }
        let longer = "1".repeat(MAX_SOFTWARE + 1);
        for software in ["", "0.1 beta", "0.1.0\n", "0.1.0-é", &longer] {
            assert!(check_software(software).is_err(), "{software:?}");
        }
    }

    #[test]
    fn small_messages_stay_small() {
        let mut wire = Vec::new();
        write_frame(&mut wire, &Order::Remove { sprite: 100 }).unwrap();
        assert_eq!(wire.len(), 4 + 2);
        wire.clear();
        write_frame(&mut wire, &Report::Ping { sent: 1 << 40 }).unwrap();
        assert!(wire.len() <= 4 + 1 + 10);
    }

    #[test]
    fn frames_follow_each_other() {
        let mut wire = Vec::new();
        for order in every_order() {
            write_frame(&mut wire, &order).unwrap();
        }
        let mut input = &wire[..];
        let mut read = Vec::new();
        while let Some(order) = read_frame::<Order>(&mut input).unwrap() {
            read.push(order);
        }
        assert_eq!(read, every_order());
    }

    #[test]
    fn a_connection_lost_mid_frame() {
        let mut wire = Vec::new();
        write_frame(&mut wire, &Order::Tick { n: 1, t: 2 }).unwrap();
        // Cut in the header and in the body.
        for cut in [1, 3, 5, wire.len() - 1] {
            let mut input = &wire[..cut];
            assert!(
                matches!(
                    read_frame::<Order>(&mut input),
                    Err(ProtocolError::Truncated)
                ),
                "cut at {cut}"
            );
        }
        // Nothing at all is a clean end.
        assert!(read_frame::<Order>(&mut &[][..]).unwrap().is_none());
    }

    /// Reads `bytes`, then fails with `kind`.
    struct Broken<'a> {
        bytes: &'a [u8],
        kind: io::ErrorKind,
    }

    impl Read for Broken<'_> {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            if self.bytes.is_empty() {
                return Err(self.kind.into());
            }
            let n = self.bytes.read(out)?;
            Ok(n)
        }
    }

    #[test]
    fn a_connection_reset_between_frames_is_its_end() {
        // Windows tells a peer that closed with data unread as a reset or an
        // abort where Linux reads the end; between frames both are the end.
        let mut wire = Vec::new();
        write_frame(&mut wire, &Order::Tick { n: 1, t: 2 }).unwrap();
        for kind in [
            io::ErrorKind::ConnectionReset,
            io::ErrorKind::ConnectionAborted,
        ] {
            let mut input = Broken { bytes: &wire, kind };
            assert_eq!(
                read_frame::<Order>(&mut input).unwrap(),
                Some(Order::Tick { n: 1, t: 2 })
            );
            assert!(read_frame::<Order>(&mut input).unwrap().is_none(), "{kind}");
            // Within a frame, it cut one off.
            for cut in [1, 5] {
                let mut input = Broken {
                    bytes: &wire[..cut],
                    kind,
                };
                assert!(
                    matches!(read_frame::<Order>(&mut input), Err(ProtocolError::Io(_))),
                    "{kind} at {cut}"
                );
            }
        }
        // Other errors stay errors.
        let mut input = Broken {
            bytes: &[],
            kind: io::ErrorKind::PermissionDenied,
        };
        assert!(matches!(
            read_frame::<Order>(&mut input),
            Err(ProtocolError::Io(_))
        ));
    }

    #[test]
    fn an_oversized_frame_is_refused_before_reading_it() {
        let header = u32::try_from(MAX_FRAME + 1).unwrap().to_le_bytes();
        assert!(matches!(
            read_frame::<Order>(&mut &header[..]),
            Err(ProtocolError::TooLarge(len)) if len == MAX_FRAME + 1
        ));
    }

    #[test]
    fn a_frame_over_a_smaller_limit_is_refused_before_reading_it() {
        let hello = Report::Hello {
            protocol: PROTOCOL,
            seed: 1,
            name: "deck".into(),
            software: SOFTWARE.into(),
            gang: String::new(),
        };
        let mut wire = Vec::new();
        write_frame(&mut wire, &hello).unwrap();
        assert_eq!(
            read_frame_within::<Report>(&mut &wire[..], MAX_REPORT).unwrap(),
            Some(hello)
        );
        // Only the header: the body is never asked for.
        let header = u32::try_from(MAX_REPORT + 1).unwrap().to_le_bytes();
        assert!(matches!(
            read_frame_within::<Report>(&mut &header[..], MAX_REPORT),
            Err(ProtocolError::TooLarge(len)) if len == MAX_REPORT + 1
        ));
        // A limit over the largest frame is the largest frame.
        let header = u32::try_from(MAX_FRAME + 1).unwrap().to_le_bytes();
        assert!(matches!(
            read_raw_within(&mut &header[..], usize::MAX),
            Err(ProtocolError::TooLarge(_))
        ));
    }

    #[test]
    fn malformed_frames() {
        let frame = |body: &[u8]| {
            let mut wire = u32::try_from(body.len()).unwrap().to_le_bytes().to_vec();
            wire.extend_from_slice(body);
            read_frame::<Order>(&mut &wire[..])
        };
        // An unknown variant.
        assert!(matches!(frame(&[200]), Err(ProtocolError::Decode(_))));
        // A message cut short within its frame: a `Tick` without fields.
        assert!(matches!(frame(&[11]), Err(ProtocolError::Decode(_))));
        // A whole message, and something after it.
        let mut body = postcard::to_stdvec(&Order::Remove { sprite: 1 }).unwrap();
        body.push(0);
        assert!(matches!(frame(&body), Err(ProtocolError::LeftOver(1))));
        // An empty frame.
        assert!(matches!(frame(&[]), Err(ProtocolError::Decode(_))));
    }

    #[test]
    fn raw_frames_pass_unchanged() {
        let mut wire = Vec::new();
        write_frame(&mut wire, &Order::Remove { sprite: 100 }).unwrap();
        let mut input = &wire[..];
        let raw = read_raw(&mut input).unwrap().unwrap();
        assert_eq!(read_raw(&mut input).unwrap(), None);
        let mut again = Vec::new();
        write_raw(&mut again, &raw).unwrap();
        assert_eq!(again, wire);
        assert_eq!(
            decode::<Order>(&raw).unwrap(),
            Order::Remove { sprite: 100 }
        );
        assert!(matches!(
            decode::<Order>(&[200]),
            Err(ProtocolError::Decode(_))
        ));
        assert!(matches!(
            write_raw(&mut again, &vec![0; MAX_FRAME + 1]),
            Err(ProtocolError::TooLarge(_))
        ));
    }

    #[test]
    fn images_carry_their_frames() {
        let a = test_pattern(4, 3);
        let b = Image::new(4, 3, vec![None; 12]).unwrap();
        let Order::Image {
            width,
            height,
            frames: count,
            pixels,
            ..
        } = Order::image(1, &[a.clone(), b.clone()]).unwrap()
        else {
            panic!("not an image");
        };
        assert_eq!((width, height, count, pixels.len()), (4, 3, 2, 96));
        assert_eq!(frames(width, height, count, &pixels).unwrap(), [a, b]);
    }

    #[test]
    fn a_fill_is_one_plain_frame() {
        let image = fill(3, 2, 0xe8247b).unwrap();
        assert_eq!((image.width(), image.height()), (3, 2));
        assert_eq!(image.drawn_count(), 6);
        assert!(
            image
                .drawn()
                .all(|(_, _, c)| c == Color::from_u32(0xe8247b))
        );
    }

    #[test]
    fn fills_that_do_not_fit() {
        assert!(matches!(
            fill(0, 2, 0),
            Err(ProtocolError::Image(ImageError::Empty))
        ));
        assert!(matches!(
            fill(2, 0, 0),
            Err(ProtocolError::Image(ImageError::Empty))
        ));
        assert!(matches!(
            fill(u32::MAX, u32::MAX, 0),
            Err(ProtocolError::TooLarge(_))
        ));
        // As large as an image of one frame may be, and a row more.
        let (side, most) = (4096, (MAX_FRAME / 4 / 4096) as u32);
        assert_eq!(fill_area(side, most).unwrap(), MAX_FRAME / 4);
        assert!(matches!(
            fill_area(side, most + 1),
            Err(ProtocolError::TooLarge(_))
        ));
    }

    #[test]
    fn images_that_do_not_fit() {
        let small = test_pattern(2, 2);
        assert!(matches!(
            Order::image(1, &[test_pattern(4, 3), small]),
            Err(ProtocolError::FrameSizes)
        ));
        for (width, height, count, len) in [
            (2, 2, 1, 15),
            (2, 2, 2, 16),
            (2, 2, 0, 0),
            (0, 2, 1, 0),
            (u32::MAX, u32::MAX, u32::MAX, 4),
        ] {
            assert!(
                frames(width, height, count, &vec![0; len]).is_err(),
                "{width}x{height}, {count} frames, {len} bytes"
            );
        }
    }
}
