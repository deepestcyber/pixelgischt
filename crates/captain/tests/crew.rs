//! Several sailors end to end: they log in and out while the game runs,
//! and the sprites stay drawn by those left.

mod common;

use std::thread;
use std::time::{Duration, Instant};

use common::{Captain, Display, Sailor, game};

const SIZE: (u32, u32) = (64, 48);

#[test]
fn sailors_come_and_go_while_the_game_runs() {
    let display = Display::new(SIZE);
    let captain = Captain::new(game("tracer"), &display, SIZE);
    let first = Sailor::new(captain.addr, 1);
    display.wait_until("the pattern", |d| d.lit() > 0);

    // A second sailor joins and gets the pattern as well.
    let second = Sailor::new(captain.addr, 2);
    captain.wait_for_sailors(2);
    assert_eq!(captain.crew.sprites(), 1);

    // The first goes down; the second draws on.
    first.sink();
    captain.wait_for_sailors(1);
    let before = display.picture();
    display.wait_until("a move after the loss", |d| d.picture() != before);

    // And a third joins late.
    let third = Sailor::new(captain.addr, 3);
    captain.wait_for_sailors(2);

    captain.stop();
    second.finish().unwrap();
    third.finish().unwrap();
    let report = display.closed();
    assert_eq!(report.counts.invalid, 0, "invalid lines");
}

#[test]
fn a_sailor_tells_the_captain_how_it_keeps_up() {
    let display = Display::new(SIZE);
    let captain = Captain::new(game("tracer"), &display, SIZE);
    let sailor = Sailor::new(captain.addr, 1);
    display.wait_until("the pattern", |d| d.lit() > 0);
    // With its tally, every 2 seconds: the batches it carried out and how
    // late, and its round at the rate it wrote.
    let deadline = Instant::now() + Duration::from_secs(10);
    let watch = loop {
        if let Some(sailor) = captain
            .crew
            .watches()
            .into_iter()
            .find(|s| s.watch.batches > 0 && s.watch.round.is_some())
        {
            // The real sailor, with its versions (ADR 39).
            assert_eq!(
                (sailor.protocol, sailor.software.as_str()),
                (
                    pixelgischt::protocol::PROTOCOL,
                    pixelgischt::protocol::SOFTWARE
                )
            );
            break sailor.watch;
        }
        assert!(Instant::now() < deadline, "no watch from the sailor");
        thread::sleep(Duration::from_millis(50));
    };
    assert!(watch.late_median >= 0.0 && watch.late_median <= watch.late_max);
    // In milliseconds, not more: the middle one, as a stall of a busy
    // machine may make the latest late by a second or more.
    assert!(watch.late_median < 1000.0, "{watch:?}");
    assert!(watch.round.unwrap() > 0.0, "{watch:?}");
    sailor.sink();
    captain.stop();
}
