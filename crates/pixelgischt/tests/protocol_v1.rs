//! Version 1 of the protocol between captain and sailors, byte by byte.
//!
//! These bytes never change (ADR 39): a captain keeps speaking version 1
//! to the sailors of releases that speak it, so a change to a message of
//! version 1 that alters its bytes breaks them. A new version adds its own
//! file beside this one; this one stays as it is. Before the first
//! release, `Hello` took its gang in place (ADR 43).

use pixelgischt::protocol::{End, Order, Report, Watch, read_frame, write_frame};

/// Each message of version 1, with the frame it travels as, in hex: the
/// length as 4 bytes little-endian, then the message in postcard.
fn reports() -> Vec<(Report, &'static str)> {
    vec![
        (
            Report::Hello {
                protocol: 1,
                seed: 0x0123_4567_89ab_cdef,
                name: "deck-7".into(),
                software: "0.1.0".into(),
                gang: "galley".into(),
            },
            "1f0000000001ef9bafcdf8acd19101066465636b2d3705302e312e300667616c6c6579",
        ),
        (Report::Ping { sent: 1_000_000 }, "0400000001c0843d"),
        (
            Report::Tally {
                pixels: 1 << 40,
                bytes: 300,
            },
            "0900000002808080808020ac02",
        ),
        (
            Report::Watch(Watch {
                batches: 30,
                late_median: 1.5,
                late_max: 12.25,
                round: Some(40.0),
            }),
            "0f000000031e0000c03f000044410100002042",
        ),
        (
            Report::Watch(Watch {
                batches: 0,
                late_median: 0.0,
                late_max: 0.0,
                round: None,
            }),
            "0b0000000300000000000000000000",
        ),
    ]
}

fn orders() -> Vec<(Order, &'static str)> {
    vec![
        (
            Order::Welcome {
                display: "wall.lan:1337".into(),
                width: 1920,
                height: 1080,
            },
            "13000000000d77616c6c2e6c616e3a31333337800fb808",
        ),
        (
            Order::Refused {
                reason: "too old".into(),
            },
            "090000000107746f6f206f6c64",
        ),
        (
            Order::Pong {
                sent: 17,
                time: u64::MAX,
            },
            "0c0000000211ffffffffffffffffff01",
        ),
        (
            Order::Image {
                id: 7,
                width: 1,
                height: 2,
                frames: 1,
                pixels: vec![255, 0, 0, 255, 0, 0, 255, 127],
            },
            "0e000000030701020108ff0000ff0000ff7f",
        ),
        (Order::Forget { id: 7 }, "020000000407"),
        (
            Order::Place {
                sprite: 300,
                image: 7,
                frame: 1,
                layer: 2,
                x: -5,
                y: 70_000,
                vx: -1.5,
                vy: 0.0,
                t: 123_456_789,
                dark: true,
            },
            "1700000005ac0207010209e0c5080000c0bf00000000959aef3a01",
        ),
        (
            Order::Move {
                sprite: 300,
                x: 10,
                y: -20,
                vx: 2.0,
                vy: -0.5,
                t: 1,
            },
            "0e00000006ac02142700000040000000bf01",
        ),
        (
            Order::Frame {
                sprite: 300,
                frame: 3,
            },
            "0400000007ac0203",
        ),
        (
            Order::Animate {
                sprite: 1,
                t: 2,
                fps: 12.0,
                end: End::Remove,
            },
            "080000000801020000404100",
        ),
        (
            Order::Animate {
                sprite: 1,
                t: 2,
                fps: 0.0,
                end: End::Loop,
            },
            "080000000801020000000001",
        ),
        (
            Order::Animate {
                sprite: 1,
                t: 2,
                fps: 8.0,
                end: End::Hold,
            },
            "080000000801020000004102",
        ),
        (Order::Expire { sprite: 1, t: 5 }, "03000000090105"),
        (Order::Remove { sprite: 1 }, "020000000a01"),
        (Order::Tick { n: 42, t: 99 }, "030000000b2a63"),
        (Order::Clear, "010000000c"),
        (
            Order::Moved {
                display: "[fd00::5]:1337".into(),
                width: 64,
                height: 32,
            },
            "120000000d0e5b666430303a3a355d3a313333374020",
        ),
        (
            Order::Map {
                image: 7,
                columns: 2,
                rows: 1,
                cells: vec![0, u16::MAX],
            },
            "090000000e0702010200ffff03",
        ),
        (
            Order::Tile {
                column: 1,
                row: 0,
                tile: 3,
            },
            "040000000f010003",
        ),
        (
            Order::Lantern {
                lantern: 2,
                x: 100,
                y: -1,
                vx: 0.0,
                vy: 3.0,
                t: 7,
                spread: 20.0,
                strength: 2.5,
                follow: Some(300),
            },
            "190000001002c801010000000000004040070000a0410000204001ac02",
        ),
        (
            Order::Lantern {
                lantern: 3,
                x: 0,
                y: 0,
                vx: 0.0,
                vy: 0.0,
                t: 0,
                spread: 1.0,
                strength: 1.0,
                follow: None,
            },
            "16000000100300000000000000000000000000803f0000803f00",
        ),
        (Order::Douse { lantern: 2 }, "020000001102"),
        (
            Order::Fill {
                id: 1,
                width: 1920,
                height: 1072,
                colour: 0xe8247b,
            },
            "0a0000001201800fb008fbc8a007",
        ),
        (Order::Drop { sprite: 1, t: 5 }, "03000000130105"),
        (
            Order::Animate {
                sprite: 1,
                t: 2,
                fps: 8.0,
                end: End::Drop,
            },
            "080000000801020000004103",
        ),
    ]
}

/// The variant's name. Exhaustive, so that a new variant does not compile
/// until it is given bytes, here or in the file of its version.
fn report_variant(report: &Report) -> &'static str {
    match report {
        Report::Hello { .. } => "Hello",
        Report::Ping { .. } => "Ping",
        Report::Tally { .. } => "Tally",
        Report::Watch(_) => "Watch",
    }
}

fn order_variant(order: &Order) -> &'static str {
    match order {
        Order::Welcome { .. } => "Welcome",
        Order::Refused { .. } => "Refused",
        Order::Pong { .. } => "Pong",
        Order::Image { .. } => "Image",
        Order::Forget { .. } => "Forget",
        Order::Place { .. } => "Place",
        Order::Move { .. } => "Move",
        Order::Frame { .. } => "Frame",
        Order::Animate { .. } => "Animate",
        Order::Expire { .. } => "Expire",
        Order::Remove { .. } => "Remove",
        Order::Tick { .. } => "Tick",
        Order::Clear => "Clear",
        Order::Moved { .. } => "Moved",
        Order::Map { .. } => "Map",
        Order::Tile { .. } => "Tile",
        Order::Lantern { .. } => "Lantern",
        Order::Douse { .. } => "Douse",
        Order::Fill { .. } => "Fill",
        Order::Drop { .. } => "Drop",
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex digits"))
        .collect()
}

fn check<M>(message: &M, wire: &str, variant: &str)
where
    M: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let mut written = Vec::new();
    write_frame(&mut written, message).expect("writing to a Vec works");
    assert_eq!(hex(&written), wire, "{variant} is written otherwise");
    let read: Option<M> = read_frame(&mut &unhex(wire)[..]).expect("version 1 reads its own bytes");
    assert_eq!(read.as_ref(), Some(message), "{variant} is read otherwise");
}

#[test]
fn every_report_of_version_1_keeps_its_bytes() {
    let reports = reports();
    let mut seen: Vec<&str> = reports.iter().map(|(r, _)| report_variant(r)).collect();
    for (report, wire) in &reports {
        check(report, wire, report_variant(report));
    }
    seen.dedup();
    assert_eq!(seen, ["Hello", "Ping", "Tally", "Watch"]);
}

#[test]
fn every_order_of_version_1_keeps_its_bytes() {
    let orders = orders();
    let mut seen: Vec<&str> = orders.iter().map(|(o, _)| order_variant(o)).collect();
    for (order, wire) in &orders {
        check(order, wire, order_variant(order));
    }
    seen.dedup();
    assert_eq!(
        seen,
        [
            "Welcome", "Refused", "Pong", "Image", "Forget", "Place", "Move", "Frame", "Animate",
            "Expire", "Remove", "Tick", "Clear", "Moved", "Map", "Tile", "Lantern", "Douse",
            "Fill", "Drop", "Animate"
        ]
    );
}
