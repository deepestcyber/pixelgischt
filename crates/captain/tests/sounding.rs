//! A sounding end to end, in process (ADR 36, plan 0013 part 4): drydock
//! as display, the captain taking a sounding once its sailor has come,
//! and the sailor drawing the rectangle, which the captain reads back from
//! drydock.

mod common;

use std::thread;
use std::time::{Duration, Instant};

use captain::sounding::{self, Reach};
use common::{Captain, Display, Sailor, game};

const SIZE: (u32, u32) = (64, 48);

#[test]
fn the_captain_reads_back_what_its_sailor_draws() {
    let display = Display::new(SIZE);
    let rules = sounding::Rules {
        every: Some(Duration::from_secs(60)),
        calm: Duration::from_millis(100),
        // Time for the sailor to draw each step, on a busy machine too.
        settle: Duration::from_secs(2),
        samples: 200,
        ..sounding::Rules::default()
    };
    let (captain, taken) = Captain::sounding(game("tracer"), &display, SIZE, rules);
    let sailor = Sailor::new(captain.addr, 1);
    let deadline = Instant::now() + Duration::from_secs(60);
    // The first may come before the sailor, empty; the sailor brings one.
    let measured =
        |t: &[sounding::Sounding]| t.iter().find(|s| s.reach != Some(Reach::Empty)).cloned();
    let sounding = loop {
        if let Some(sounding) = measured(&taken.lock().unwrap()) {
            break sounding;
        }
        assert!(Instant::now() < deadline, "no sounding");
        thread::sleep(Duration::from_millis(20));
    };
    // Nobody else draws: every step is all ours, up to the whole display.
    assert_eq!(sounding.display, "drydock");
    assert!(sounding.steps.len() >= 3, "{sounding}");
    for step in &sounding.steps {
        assert!(step.share > 0.95, "{sounding}");
    }
    assert_eq!(sounding.reach, Some(Reach::All(64 * 48)));
    // Then the figurehead.
    display.wait_until("the pattern", |d| d.lit() > 0 && d.lit() < 64 * 48);
    captain.stop();
    sailor.finish().unwrap();
}
