//! The spyglass between a sailor and a captain over TCP: both sides talk as
//! if it were not there, and every message is in the log.

use std::net::{TcpListener, TcpStream};
use std::thread;

use pixelgischt::protocol::{Order, PROTOCOL, Report, read_frame, write_frame};
use spyglass::{Log, watch};

#[test]
fn watches_a_login_both_ways() {
    let captain = TcpListener::bind("127.0.0.1:0").unwrap();
    let spyglass = TcpListener::bind("127.0.0.1:0").unwrap();
    let (captain_at, spyglass_at) = (
        captain.local_addr().unwrap(),
        spyglass.local_addr().unwrap(),
    );

    let commanding = thread::spawn(move || {
        let (stream, _) = captain.accept().unwrap();
        let hello: Option<Report> = read_frame(&mut &stream).unwrap();
        write_frame(
            &mut &stream,
            &Order::Welcome {
                display: "wall:1337".into(),
                width: 64,
                height: 48,
            },
        )
        .unwrap();
        // Closes once the sailor has gone.
        let after: Option<Report> = read_frame(&mut &stream).unwrap();
        (hello, after)
    });
    let watching = thread::spawn(move || {
        let (sailor, _) = spyglass.accept().unwrap();
        let captain = TcpStream::connect(captain_at).unwrap();
        let log = Log::new(Vec::new());
        watch(&sailor, &captain, 1, &log);
        String::from_utf8(log.into_inner()).unwrap()
    });

    let sailor = TcpStream::connect(spyglass_at).unwrap();
    let hello = Report::Hello {
        protocol: PROTOCOL,
        seed: 9,
        name: "deck".into(),
        software: "0.1.0".into(),
        gang: "galley".into(),
    };
    write_frame(&mut &sailor, &hello).unwrap();
    let welcome: Option<Order> = read_frame(&mut &sailor).unwrap();
    assert!(matches!(welcome, Some(Order::Welcome { width: 64, .. })));
    drop(sailor);

    assert_eq!(commanding.join().unwrap(), (Some(hello), None));
    let log = watching.join().unwrap();
    let lines: Vec<&str> = log
        .lines()
        .map(|line| line.split_once(" #").unwrap().1)
        .collect();
    assert_eq!(lines.len(), 4, "{log}");
    assert_eq!(
        lines[0],
        format!(
            "1 sailor  Hello {{ protocol: {PROTOCOL}, seed: 9, name: \"deck\", software: \"0.1.0\", gang: \"galley\" }}"
        )
    );
    assert_eq!(
        lines[1],
        "1 captain Welcome { display: \"wall:1337\", width: 64, height: 48 }"
    );
    assert!(lines.contains(&"1 sailor  closed the connection"), "{log}");
    // The captain side ends once the spyglass has closed it.
    assert!(
        lines[2..].iter().any(|l| l.starts_with("1 captain ")),
        "{log}"
    );
}
