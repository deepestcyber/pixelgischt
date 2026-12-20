//! The sailor's estimate of the captain's clock, over TCP on loopback.
//!
//! Captain and sailor run in one process here, so both clocks are the same
//! monotonic clock started at different moments, and the true offset is
//! known: the estimate must lie within half a round trip of it.

use std::io::BufReader;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use captain::crew::Crew;
use captain::crew::Station;
use captain::logbook::Logbook;
use captain::sailor::serve;
use pixelgischt::Color;
use pixelgischt::link::Link;
use pixelgischt::protocol::{PING_INTERVAL, SILENCE};
use rand::SeedableRng;
use rand::rngs::Xoshiro256PlusPlus;
use sailor::battery::{Battery, Painter};
use sailor::captain::{BURST, BURST_GAP, Logs, Orders, Pace, login, obey, ping};
use sailor::clock::Clock;
use sailor::fleet::Fleet;
use sailor::output::Tally;
use sailor::watch::Lateness;

const PACE: Pace = Pace {
    silence: SILENCE,
    frame: Duration::from_millis(5),
};

#[test]
fn the_sailor_knows_the_captains_clock() {
    let muster = TcpListener::bind("127.0.0.1:0").unwrap();
    let captain_addr = muster.local_addr().unwrap();
    let captain_clock = Instant::now();
    let crew = Crew::new(
        captain_clock,
        Station {
            name: "nowhere".into(),
            display: "127.0.0.1:1".into(),
            size: (64, 48),
        },
    );
    let stop_captain = Arc::new(AtomicBool::new(false));
    let stop = Arc::clone(&stop_captain);
    let captain_thread = thread::spawn(move || {
        let (stream, _) = muster.accept().unwrap();
        serve(
            Link::plain(stream),
            &crew,
            &Logbook::new(),
            SILENCE,
            &|| true,
            &stop,
        )
        .unwrap();
    });

    // The sailor starts later: the captain's clock is ahead.
    thread::sleep(Duration::from_millis(30));
    let sailor_clock = Instant::now();
    let stream = TcpStream::connect(captain_addr).unwrap();
    stream.set_nodelay(true).unwrap();
    let station = login(&mut &stream, &mut &stream, 1, "deck", "").unwrap();
    let painter = Painter {
        display: station.size,
        rng: Xoshiro256PlusPlus::seed_from_u64(1),
    };
    let stop_sailor = Arc::new(AtomicBool::new(false));
    let pinging = {
        let (mut out, stop) = (stream.try_clone().unwrap(), Arc::clone(&stop_sailor));
        thread::spawn(move || {
            ping(
                &mut out,
                sailor_clock,
                &Logs {
                    tally: &Tally::new(),
                    lateness: &Lateness::new(),
                    fleet: &Fleet::new(Vec::new()),
                },
                &stop,
            )
        })
    };
    let obeying = thread::spawn(move || {
        let mut battery = Battery::new(Vec::new(), painter, Color::BLACK);
        let fleet = Fleet::new(Vec::new());
        let mut clock = Clock::new(sailor_clock);
        let obeyed = obey(
            &mut BufReader::new(&stream),
            || {
                let _ = stream.shutdown(Shutdown::Both);
            },
            &mut Orders::default(),
            &mut battery,
            &fleet,
            &mut clock,
            &Lateness::new(),
            PACE,
        );
        (obeyed, clock)
    });

    // The burst and three pings after it: more than one past the burst
    // even when a busy machine delays two, and more samples for the
    // shortest round trip.
    thread::sleep(BURST_GAP * (BURST - 1) + PING_INTERVAL * 3 + Duration::from_secs(1));
    stop_captain.store(true, Ordering::Relaxed);
    captain_thread.join().unwrap();
    let (obeyed, clock) = obeying.join().unwrap();
    obeyed.unwrap();
    stop_sailor.store(true, Ordering::Relaxed);
    let _ = pinging.join().unwrap();

    assert!(clock.taken() > u64::from(BURST), "{} pongs", clock.taken());
    let estimate = clock.estimate().unwrap();
    let truth = i64::try_from((sailor_clock - captain_clock).as_micros()).unwrap();
    let error = estimate.offset - truth;
    eprintln!(
        "loopback: {} pongs, offset {} µs, true {truth} µs, error {error} µs, \
         round trip {} µs",
        clock.taken(),
        estimate.offset,
        estimate.round_trip
    );
    // Whole microseconds on both sides may cost one each.
    assert!(
        error.unsigned_abs() <= estimate.round_trip / 2 + 2,
        "error {error} µs, round trip {} µs",
        estimate.round_trip
    );
    // Nothing held back, as Nagle's algorithm would for 40 ms in every
    // round trip; the shortest of them, on a busy machine too, well under.
    assert!(estimate.round_trip < 30_000, "{estimate:?}");
}
