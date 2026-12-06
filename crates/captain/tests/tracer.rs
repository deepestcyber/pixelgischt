//! The tracer game end to end, in process: drydock as display, the captain
//! with the game in a helm, and one sailor following it.

mod common;

use common::{Captain, Display, Sailor, game};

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
