//! The tracer game end to end, in process: drydock as display, the captain
//! with the game in a helm, and one sailor following it.

mod common;

use captain::bridge::{Call, Pace};
use common::{Captain, Display, Sailor, game};
use sailor::captain::{Leave, Station};

const SIZE: (u32, u32) = (64, 48);

#[test]
fn the_tracer_crosses_the_display_through_a_sailor() {
    let display = Display::new(SIZE);
    let captain = Captain::new(game("tracer"), &display, SIZE);
    let sailor = Sailor::new(captain.addr, 1);

    // The pattern shows up, and moves on.
    display.wait_until("the pattern", |d| d.lit() > 0);
    let first = display.picture();
    display.wait_until("a move", |d| d.picture() != first);

    // The captain closes; the sailor stops obeying without error.
    captain.stop();
    sailor.finish().unwrap();

    // Only whole, valid lines reached the display.
    let report = display.closed();
    assert!(report.counts.pixels > 0);
    assert_eq!(report.counts.invalid, 0, "invalid lines");
    assert_eq!(report.counts.overlong, 0, "overlong lines");
}

#[test]
fn the_crew_moves_to_another_display_and_the_game_starts_there() {
    let hall = Display::new(SIZE);
    let foyer = Display::new((48, 32));
    let captain = Captain::with_displays(
        game("tracer"),
        &[("hall", &hall), ("foyer", &foyer)],
        SIZE,
        Pace::at(100),
    );
    let sailor = Sailor::new(captain.addr, 1);
    hall.wait_until("the pattern in the hall", |d| d.lit() > 0);

    captain.input.send(Call::Shift("foyer".into())).unwrap();
    // The sailor is told to leave; one that logs in now draws in the foyer.
    assert_eq!(
        sailor.finish().unwrap(),
        Leave::Moved(Station {
            display: foyer.addr.clone(),
            size: (48, 32)
        })
    );
    let sailor = Sailor::new(captain.addr, 1);
    foyer.wait_until("the pattern in the foyer", |d| d.lit() > 0);
    let first = foyer.picture();
    foyer.wait_until("a move in the foyer", |d| d.picture() != first);

    captain.stop();
    sailor.finish().unwrap();
}
