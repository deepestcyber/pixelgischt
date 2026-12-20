//! Following the captain: logging in, then carrying out its orders, in the
//! protocol of [`pixelgischt::protocol`] (`docs/protocol.md`).
//!
//! What the orders mean for the sprites is kept in [`Orders`]; this module
//! reads them, holds batches back until they are whole, steps the sprites
//! frame by frame on the captain's clock and publishes. Pongs show that the
//! captain is still there and set the sailor's [`Clock`]. Layers are taken
//! in but do not order the drawing yet.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::mem;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use pixelgischt::link::LinkError;
use pixelgischt::protocol::{
    Order, PING_INTERVAL, PROTOCOL, ProtocolError, Report, SOFTWARE, TALLY_INTERVAL, read_frame,
    write_frame,
};

use crate::battery::Battery;
use crate::clock::Clock;
use crate::fleet::Fleet;
pub use crate::orders::Orders;
use crate::output::Tally;
use crate::watch::Lateness;

#[derive(Debug, thiserror::Error)]
pub enum CaptainError {
    #[error("talking to the captain: {0}")]
    Protocol(#[from] ProtocolError),
    #[error("the captain closed the connection before welcoming the sailor")]
    Closed,
    #[error("the captain refused the sailor: {0}")]
    Refused(String),
    #[error("the captain did not start with Welcome")]
    NoWelcome,
    #[error("the captain sent Welcome again")]
    WelcomeAgain,
    #[error("the captain referred to image {0}, which it never sent")]
    UnknownImage(u32),
    #[error("image {image} has no frame {frame}")]
    UnknownFrame { image: u32, frame: u32 },
    #[error("the captain forgot image {0}, which a sprite still shows")]
    ImageInUse(u32),
    #[error("the captain referred to sprite {0}, which is not there")]
    UnknownSprite(u32),
    #[error("a map of {columns}x{rows} cells came with {cells} cells")]
    MapSize {
        columns: u32,
        rows: u32,
        cells: usize,
    },
    #[error("the captain set a tile before laying a map")]
    NoMap,
    #[error("cell {column},{row} is outside the map")]
    OutsideMap { column: u32, row: u32 },
    #[error(
        "the captain gave lantern {0} a spread, strength or velocity that is no number, or out of range"
    )]
    BadLantern(u32),
    #[error("the captain referred to lantern {0}, which is not lit")]
    UnknownLantern(u32),
    #[error("no Pong from the captain for {0:?}")]
    Silent(Duration),
    #[error("the captain gave sprite {0} a velocity or frame rate that is no number, or negative")]
    BadNumber(u32),
    #[error("the captain answered a ping sent at {sent} µs, after it came back at {received} µs")]
    BadPong { sent: u64, received: u64 },
}

/// Where the display is and its size, as the captain says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Station {
    pub display: String,
    pub size: (u32, u32),
}

/// Why the sailor stopped obeying, short of an error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Leave {
    /// The captain closed the connection.
    Closed,
    /// The crew moves to another display: leave this one, log in again.
    Moved(Station),
}

/// What the sailor says when its link to the captain fails before the
/// login. A captain closes it without a word while too many log in at once
/// from one address, so the sailor says so rather than only that it ended.
pub fn link_failed(e: LinkError) -> anyhow::Error {
    match e {
        LinkError::Closed => anyhow::anyhow!(
            "closed before the login, as a captain does while too many sailors \
             log in at once from one address; trying again"
        ),
        e => e.into(),
    }
}

/// Logs in: says hello with `seed`, `name` and `gang`, empty for none, and
/// reads the captain's answer.
pub fn login(
    input: &mut impl Read,
    out: &mut impl Write,
    seed: u64,
    name: &str,
    gang: &str,
) -> Result<Station, CaptainError> {
    write_frame(
        out,
        &Report::Hello {
            protocol: PROTOCOL,
            seed,
            name: name.to_string(),
            software: SOFTWARE.to_string(),
            gang: gang.to_string(),
        },
    )?;
    out.flush().map_err(ProtocolError::from)?;
    match read_frame(input)? {
        None => Err(CaptainError::Closed),
        Some(Order::Welcome {
            display,
            width,
            height,
        }) => Ok(Station {
            display,
            size: (width, height),
        }),
        Some(Order::Refused { reason }) => Err(CaptainError::Refused(reason)),
        Some(_) => Err(CaptainError::NoWelcome),
    }
}

/// Microseconds on `clock` since `since`.
fn micros(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_micros()).unwrap_or(u64::MAX)
}

/// Pings sent in quick succession after logging in, so the clock has a
/// good estimate soon.
pub const BURST: u32 = 5;

/// The gap between the pings of a [`BURST`].
pub const BURST_GAP: Duration = Duration::from_millis(50);

/// What the sailor tells the captain beside its pings: what it wrote, how
/// late its batches were, and the broadsides it draws (ADR 21, ADR 34).
pub struct Logs<'a> {
    pub tally: &'a Tally,
    pub lateness: &'a Lateness,
    pub fleet: &'a Fleet,
}

/// Sends a [`BURST`] of pings, then one every [`PING_INTERVAL`], with the
/// time since `clock`, until `stop` is set or writing fails. With a ping
/// every [`TALLY_INTERVAL`] goes what the tally counted since this started
/// (since the login), then the sailor's watch over that time: how late its
/// batches were, and how long its round takes at the rate it wrote.
pub fn ping(
    out: &mut impl Write,
    clock: Instant,
    logs: &Logs,
    stop: &AtomicBool,
) -> Result<(), ProtocolError> {
    let tally = logs.tally;
    let base = tally.read();
    let mut tallied = Instant::now();
    let mut last = base;
    let mut sent = 0;
    while !stop.load(Ordering::Relaxed) {
        write_frame(
            out,
            &Report::Ping {
                sent: micros(clock),
            },
        )?;
        if tallied.elapsed() >= TALLY_INTERVAL {
            let (pixels, bytes) = tally.read();
            write_frame(
                out,
                &Report::Tally {
                    pixels: pixels - base.0,
                    bytes: bytes - base.1,
                },
            )?;
            #[allow(clippy::cast_precision_loss)]
            // Why: a rate in bytes a second needs no more than an f64 holds.
            let rate = bytes.saturating_sub(last.1) as f64 / tallied.elapsed().as_secs_f64();
            let watch = logs.lateness.report(logs.fleet, rate);
            write_frame(out, &Report::Watch(watch))?;
            last = (pixels, bytes);
            tallied = Instant::now();
        }
        out.flush()?;
        sent += 1;
        let gap = gap_after(sent);
        // Short naps, so stopping does not wait a whole interval.
        let next = Instant::now() + gap;
        while Instant::now() < next && !stop.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(20));
        }
    }
    Ok(())
}

/// The wait after ping number `sent`, counted from 1: the first
/// [`BURST`] come [`BURST_GAP`] apart, the rest [`PING_INTERVAL`].
fn gap_after(sent: u32) -> Duration {
    if sent < BURST {
        BURST_GAP
    } else {
        PING_INTERVAL
    }
}

/// How the sailor keeps pace with the captain.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    /// The captain counts as gone after this long without a `Pong`:
    /// [`SILENCE`](pixelgischt::protocol::SILENCE) but in tests.
    pub silence: Duration,
    /// How often moving and animated sprites are drawn anew.
    pub frame: Duration,
}

/// An order as it came in, and when, on the sailor's clock.
type Incoming = Result<Option<(Order, u64)>, ProtocolError>;

/// Carries out the captain's orders until it closes the connection, moves
/// the crew to another display, falls silent or sends something wrong.
///
/// A thread reads the orders from `input`; batches are held back until
/// their `Tick` and until the clock knows the captain's time, then carried
/// out whole and published once. In between, sprites are stepped once a
/// [`Pace::frame`]. On the way out `close` is called, which must end any
/// read on `input` still waiting, such as by shutting the connection down.
///
/// What the captain ordered stays in `orders`, to
/// [`abandon`](Orders::abandon) once it is gone. Pongs go into `clock`,
/// whose own clock must be the one the pings were sent with. How late each
/// batch was carried out goes into `lateness`.
#[allow(clippy::too_many_arguments)] // What obeying works on, plainly.
pub fn obey(
    input: &mut (impl Read + Send),
    close: impl FnOnce(),
    orders: &mut Orders,
    battery: &mut Battery,
    fleet: &Fleet,
    clock: &mut Clock,
    lateness: &Lateness,
    pace: Pace,
) -> Result<Leave, CaptainError> {
    let (send, incoming) = mpsc::channel::<Incoming>();
    let own = clock.start();
    thread::scope(|scope| {
        scope.spawn(move || {
            loop {
                let read =
                    read_frame::<Order>(input).map(|order| order.map(|order| (order, micros(own))));
                let ended = !matches!(read, Ok(Some(_)));
                if send.send(read).is_err() || ended {
                    return;
                }
            }
        });
        let helmed = helm(&incoming, orders, battery, fleet, clock, lateness, pace);
        close();
        helmed
    })
}

/// The loop of [`obey`], on orders from `incoming`.
fn helm(
    incoming: &mpsc::Receiver<Incoming>,
    orders: &mut Orders,
    battery: &mut Battery,
    fleet: &Fleet,
    clock: &mut Clock,
    lateness: &Lateness,
    pace: Pace,
) -> Result<Leave, CaptainError> {
    let mut heard = Instant::now();
    // Complete batches not carried out yet, each with its tick's time, and
    // the one coming in.
    let mut batches: VecDeque<(Vec<Order>, u64)> = VecDeque::new();
    let mut batch = Vec::new();
    // The captain's time never runs back here, even when the estimate does.
    let mut now = 0;
    let mut next_frame = Instant::now();
    loop {
        let wait = next_frame.saturating_duration_since(Instant::now());
        match incoming.recv_timeout(wait) {
            Ok(Ok(Some((Order::Pong { sent, time }, received)))) => {
                heard = Instant::now();
                if !clock.sample(sent, time, received) {
                    return Err(CaptainError::BadPong { sent, received });
                }
                report(clock);
            }
            Ok(Ok(Some((Order::Tick { t, .. }, _)))) => {
                batches.push_back((mem::take(&mut batch), t));
            }
            // Between games: what is left of the game is the caller's to
            // take off.
            Ok(Ok(Some((
                Order::Moved {
                    display,
                    width,
                    height,
                },
                _,
            )))) => {
                return Ok(Leave::Moved(Station {
                    display,
                    size: (width, height),
                }));
            }
            Ok(Ok(Some((order, _)))) => batch.push(order),
            Ok(Ok(None)) => return Ok(Leave::Closed),
            Ok(Err(e)) => return Err(e.into()),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            // The reader says why it stops before it does; this is not
            // reached, but would mean the same.
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(Leave::Closed),
        }
        if heard.elapsed() > pace.silence {
            return Err(CaptainError::Silent(heard.elapsed()));
        }
        // Nothing depends on time before the captain's time is known.
        let Some(time) = clock.captain_now() else {
            continue;
        };
        now = now.max(time);
        let mut changed = false;
        while let Some((batch, t)) = batches.pop_front() {
            for order in batch {
                orders.carry_out(order, battery)?;
            }
            lateness.batch(t, time);
            changed = true;
        }
        let frame_due = Instant::now() >= next_frame;
        if changed || frame_due {
            changed |= orders.step(now, battery);
        }
        if changed {
            // Wakes take the world beneath as it is now.
            battery.publish_over(fleet, |x, y| orders.world_at(now, x, y));
        }
        if frame_due {
            next_frame += pace.frame;
            // Behind: no catching up, the next frame comes a frame from now.
            if next_frame < Instant::now() {
                next_frame = Instant::now() + pace.frame;
            }
        }
    }
}

/// Says what the clock believes once the first burst is in, then about
/// once a minute.
fn report(clock: &Clock) {
    let taken = clock.taken();
    if taken != u64::from(BURST) && !taken.is_multiple_of(60) {
        return;
    }
    if let Some(estimate) = clock.estimate() {
        crate::note!(
            "sailor: captain's clock is {} µs ahead, ± {} µs",
            estimate.offset,
            estimate.round_trip / 2
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battery::tests::{battery, columns, solid};
    use pixelgischt::Image;
    use pixelgischt::protocol::SILENCE;

    #[test]
    fn a_link_closed_before_the_login_says_why() {
        let closed = link_failed(LinkError::Closed).to_string();
        assert!(closed.contains("too many sailors"), "{closed}");
        assert!(closed.contains("trying again"), "{closed}");
        // Any other failure is told as it is.
        let other = std::io::Error::new(std::io::ErrorKind::TimedOut, "timed out");
        assert_eq!(link_failed(LinkError::Io(other)).to_string(), "timed out");
    }

    fn frames(orders: &[Order]) -> Vec<u8> {
        let mut wire = Vec::new();
        for order in orders {
            write_frame(&mut wire, order).unwrap();
        }
        wire
    }

    fn image(id: u32, frames: &[Image]) -> Order {
        Order::image(id, frames).unwrap()
    }

    fn place(sprite: u32, image: u32, frame: u32, x: i32) -> Order {
        Order::Place {
            sprite,
            image,
            frame,
            layer: 0,
            x,
            y: 0,
            vx: 0.0,
            vy: 0.0,
            t: 0,
            dark: false,
        }
    }

    fn welcome() -> Order {
        Order::Welcome {
            display: "wall:1337".into(),
            width: 64,
            height: 48,
        }
    }

    #[test]
    fn login_says_hello_and_reads_the_welcome() {
        let mut sent = Vec::new();
        let station = login(
            &mut &frames(&[welcome()])[..],
            &mut sent,
            42,
            "deck",
            "galley",
        )
        .unwrap();
        assert_eq!(
            read_frame::<Report>(&mut &sent[..]).unwrap(),
            Some(Report::Hello {
                protocol: PROTOCOL,
                seed: 42,
                name: "deck".into(),
                software: env!("CARGO_PKG_VERSION").into(),
                gang: "galley".into(),
            })
        );
        assert_eq!(
            station,
            Station {
                display: "wall:1337".into(),
                size: (64, 48)
            }
        );
    }

    #[test]
    fn login_fails_without_welcome() {
        let mut sink = Vec::new();
        let mut attempt = |orders: &[Order]| login(&mut &frames(orders)[..], &mut sink, 1, "a", "");
        assert!(matches!(attempt(&[]), Err(CaptainError::Closed)));
        assert!(matches!(
            attempt(&[Order::Tick { n: 0, t: 0 }]),
            Err(CaptainError::NoWelcome)
        ));
        assert!(matches!(
            attempt(&[Order::Refused { reason: "old".into() }]),
            Err(CaptainError::Refused(reason)) if reason == "old"
        ));
        assert!(matches!(
            login(&mut &[1, 0, 0][..], &mut sink, 1, "a", ""),
            Err(CaptainError::Protocol(ProtocolError::Truncated))
        ));
    }

    #[test]
    fn pings_carry_the_sailors_clock() {
        let stop = AtomicBool::new(false);
        let mut wire = Vec::new();
        let clock = Instant::now() - Duration::from_secs(2);
        // A writer that stops the pinging after the first ping.
        struct Once<'a>(&'a mut Vec<u8>, &'a AtomicBool);
        impl Write for Once<'_> {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                self.1.store(true, Ordering::Relaxed);
                Ok(())
            }
        }
        ping(
            &mut Once(&mut wire, &stop),
            clock,
            &Logs {
                tally: &Tally::new(),
                lateness: &Lateness::new(),
                fleet: &Fleet::new(vec![]),
            },
            &stop,
        )
        .unwrap();
        let mut input = &wire[..];
        let Some(Report::Ping { sent }) = read_frame(&mut input).unwrap() else {
            panic!("no ping");
        };
        assert!(sent >= 2_000_000, "{sent}");
        assert!(input.is_empty());
    }

    #[test]
    fn pings_come_in_a_burst_first() {
        let stop = AtomicBool::new(false);
        // A writer that notes when each ping goes out, and stops the
        // pinging after the burst.
        struct Noted<'a>(Vec<Instant>, &'a AtomicBool);
        impl Write for Noted<'_> {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                self.0.push(Instant::now());
                if self.0.len() == BURST as usize {
                    self.1.store(true, Ordering::Relaxed);
                }
                Ok(())
            }
        }
        let mut noted = Noted(Vec::new(), &stop);
        ping(
            &mut noted,
            Instant::now(),
            &Logs {
                tally: &Tally::new(),
                lateness: &Lateness::new(),
                fleet: &Fleet::new(vec![]),
            },
            &stop,
        )
        .unwrap();
        assert_eq!(noted.0.len(), BURST as usize);
        // Never sooner than the burst's gap; the middle gap of the burst well
        // under an interval, as a stall of a busy machine may stretch one.
        let mut gaps: Vec<Duration> = noted.0.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(gaps.iter().all(|&gap| gap >= BURST_GAP), "{gaps:?}");
        gaps.sort_unstable();
        assert!(gaps[gaps.len() / 2] < PING_INTERVAL / 2, "{gaps:?}");
    }

    #[test]
    fn the_burst_has_its_gap_and_then_the_interval() {
        for sent in 1..BURST {
            assert_eq!(gap_after(sent), BURST_GAP, "{sent}");
        }
        assert_eq!(gap_after(BURST), PING_INTERVAL);
        assert_eq!(gap_after(BURST + 100), PING_INTERVAL);
        assert!(BURST_GAP < PING_INTERVAL / 2);
    }

    #[test]
    fn tallies_go_with_pings_and_count_from_the_start() {
        let stop = AtomicBool::new(false);
        // Written before the login: not this stay's.
        let tally = Tally::new();
        tally.add(b"PX 0 0 000000\n");
        // A writer that writes more pixels with each ping and stops the
        // pinging once a tally went out.
        struct Tallied<'a>(Vec<u8>, &'a Tally, &'a AtomicBool);
        impl Write for Tallied<'_> {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                self.1.add(b"PX 1 1 ffffff\n");
                let mut input = &self.0[..];
                while let Ok(Some(report)) = read_frame::<Report>(&mut input) {
                    if matches!(report, Report::Tally { .. }) {
                        self.2.store(true, Ordering::Relaxed);
                    }
                }
                Ok(())
            }
        }
        let mut out = Tallied(Vec::new(), &tally, &stop);
        let started = Instant::now();
        let (lateness, fleet) = (Lateness::new(), Fleet::new(vec![]));
        lateness.batch(1_000_000, 1_004_000);
        let logs = Logs {
            tally: &tally,
            lateness: &lateness,
            fleet: &fleet,
        };
        ping(&mut out, Instant::now(), &logs, &stop).unwrap();
        assert!(started.elapsed() >= TALLY_INTERVAL);
        let mut input = &out.0[..];
        let mut pings = 0;
        let mut tallies = Vec::new();
        let mut watches = Vec::new();
        while let Some(report) = read_frame::<Report>(&mut input).unwrap() {
            match report {
                Report::Ping { .. } => pings += 1,
                Report::Tally { pixels, bytes } => tallies.push((pixels, bytes)),
                Report::Watch(watch) => {
                    // Right after its tally.
                    assert_eq!(watches.len() + 1, tallies.len());
                    watches.push(watch);
                }
                Report::Hello { .. } => panic!("hello"),
            }
        }
        // One line a ping, before the tally that went with the last.
        let lines = pings - 1;
        assert_eq!(tallies, [(lines, lines * 14)]);
        // The watch: the batch 4 ms late; nothing drawn, so no round.
        assert_eq!(watches.len(), 1);
        assert_eq!(watches[0].batches, 1);
        assert!((watches[0].late_max - 4.0).abs() < 0.01, "{watches:?}");
        assert_eq!(watches[0].round, Some(0.0));
    }

    const PACE: Pace = Pace {
        silence: SILENCE,
        frame: Duration::from_millis(10),
    };

    /// Obeys the orders in `input` on the test battery, which holds two
    /// sprites of its own.
    fn obey_on(
        input: &mut (impl Read + Send),
        battery: &mut Battery,
        clock: &mut Clock,
        pace: Pace,
    ) -> Result<Leave, CaptainError> {
        let fleet = Fleet::new(battery.broadsides());
        obey(
            input,
            || {},
            &mut Orders::default(),
            battery,
            &fleet,
            clock,
            &Lateness::new(),
            pace,
        )
    }

    fn pong(time: u64) -> Order {
        Order::Pong { sent: 0, time }
    }

    fn tick() -> Order {
        Order::Tick { n: 1, t: 0 }
    }

    #[test]
    fn pongs_set_the_clock() {
        let mut battery = battery();
        let mut clock = Clock::new(Instant::now());
        let wire = frames(&[pong(5_000_000_000)]);
        obey_on(&mut &wire[..], &mut battery, &mut clock, PACE).unwrap();
        assert_eq!(clock.taken(), 1);
        assert!(clock.captain_now().unwrap() > 5_000_000_000);

        // An answer to a ping not yet sent.
        let wire = frames(&[Order::Pong {
            sent: u64::MAX,
            time: 0,
        }]);
        assert!(matches!(
            obey_on(&mut &wire[..], &mut battery, &mut clock, PACE),
            Err(CaptainError::BadPong { sent: u64::MAX, .. })
        ));
        assert_eq!(clock.taken(), 1);
    }

    #[test]
    fn batches_wait_for_their_tick_and_the_clock() {
        let batch = || vec![image(1, &[solid(2, 1)]), place(7, 1, 0, 10), tick()];
        // No pong: the captain's time is not known, nothing is drawn.
        let mut waiting = battery();
        let wire = frames(&batch());
        let mut clock = Clock::new(Instant::now());
        obey_on(&mut &wire[..], &mut waiting, &mut clock, PACE).unwrap();
        assert_eq!(waiting.len(), 2);

        // A batch before the pong waits for it; one without its tick waits
        // for that.
        let mut battery = battery();
        let mut orders = batch();
        orders.push(pong(0));
        orders.push(place(8, 1, 0, 14));
        let wire = frames(&orders);
        obey_on(&mut &wire[..], &mut battery, &mut clock, PACE).unwrap();
        assert_eq!(battery.len(), 3);
        assert_eq!(battery.sprite(2).1, Some((10, 0)));
    }

    #[test]
    fn published_once_per_batch() {
        let mut battery = battery();
        let fleet = Fleet::new(battery.broadsides());
        let before = fleet.generation();
        let wire = frames(&[
            pong(0),
            image(1, &[solid(2, 1)]),
            place(7, 1, 0, 10),
            place(8, 1, 0, 14),
            tick(),
        ]);
        obey(
            &mut &wire[..],
            || {},
            &mut Orders::default(),
            &mut battery,
            &fleet,
            &mut Clock::new(Instant::now()),
            &Lateness::new(),
            PACE,
        )
        .unwrap();
        let (generation, broadsides) = fleet.load();
        assert_eq!(generation, before + 1);
        assert_eq!(
            columns(&broadsides[2]).len() + columns(&broadsides[3]).len(),
            4
        );
    }

    #[test]
    fn sprites_move_between_orders() {
        let mut battery = battery();
        let mut clock = Clock::new(Instant::now());
        // The captain's clock reads 0 at the pong; the sprite moves at 20
        // px/s from 0, and the captain says nothing more for a second.
        let moving = Order::Place {
            sprite: 7,
            image: 1,
            frame: 0,
            layer: 0,
            x: 0,
            y: 0,
            vx: 20.0,
            vy: 0.0,
            t: 0,
            dark: false,
        };
        let wire = frames(&[pong(0), image(1, &[solid(1, 1)]), moving, tick()]);
        let started = Instant::now();
        obey_on(
            &mut Pause(&wire[..], Duration::from_secs(1)),
            &mut battery,
            &mut clock,
            PACE,
        )
        .unwrap();
        let seconds = started.elapsed().as_secs_f64();
        let (x, _) = battery.sprite(2).1.unwrap();
        // Never ahead of its time: the pong came after the start, and a
        // frame rounds to the next pixel at most. Where exactly it is at a
        // given time is the orders' test (sprites_follow_their_trajectories);
        // here it is that the sailor moves it between orders, frame by frame,
        // well past half its way unless the machine stalled for half a second.
        assert!(
            f64::from(x) <= 20.0 * seconds + 1.5,
            "at {x} after {seconds:.3} s"
        );
        assert!(x >= 10, "at {x} after {seconds:.3} s");
    }

    #[test]
    fn close_is_called_on_the_way_out() {
        let mut battery = battery();
        let fleet = Fleet::new(battery.broadsides());
        let mut closed = false;
        let wire = frames(&[welcome()]);
        let obeyed = obey(
            &mut &wire[..],
            || closed = true,
            &mut Orders::default(),
            &mut battery,
            &fleet,
            &mut Clock::new(Instant::now()),
            &Lateness::new(),
            PACE,
        );
        // The batch is never carried out without a clock: Welcome is held
        // back with it, and the connection ends first.
        assert!(obeyed.is_ok());
        assert!(closed);
    }

    #[test]
    fn a_move_ends_obeying_with_the_new_display() {
        let mut battery = battery();
        let mut clock = Clock::new(Instant::now());
        let moved = Order::Moved {
            display: "foyer:1234".into(),
            width: 32,
            height: 16,
        };
        // Comes alone, not in a batch, and is not held back for the clock;
        // what follows is not read.
        let wire = frames(&[moved, Order::Remove { sprite: 3 }, tick()]);
        assert_eq!(
            obey_on(&mut &wire[..], &mut battery, &mut clock, PACE).unwrap(),
            Leave::Moved(Station {
                display: "foyer:1234".into(),
                size: (32, 16)
            })
        );
    }

    #[test]
    fn wrong_orders_end_obeying() {
        let mut battery = battery();
        let mut clock = Clock::new(Instant::now());
        let wire = frames(&[pong(0), welcome(), tick()]);
        assert!(matches!(
            obey_on(&mut &wire[..], &mut battery, &mut clock, PACE),
            Err(CaptainError::WelcomeAgain)
        ));
        let wire = frames(&[pong(0), Order::Remove { sprite: 3 }, tick()]);
        assert!(matches!(
            obey_on(&mut &wire[..], &mut battery, &mut clock, PACE),
            Err(CaptainError::UnknownSprite(3))
        ));
    }

    #[test]
    fn malformed_frames_end_obeying() {
        let mut battery = battery();
        let mut clock = Clock::new(Instant::now());
        assert!(matches!(
            obey_on(&mut &[1, 0, 0, 0, 200][..], &mut battery, &mut clock, PACE),
            Err(CaptainError::Protocol(ProtocolError::Decode(_)))
        ));
    }

    #[test]
    fn a_captain_without_pongs_counts_as_gone() {
        let mut battery = battery();
        let mut clock = Clock::new(Instant::now());
        // Each frame takes two reads, 60 ms: pongs come 120 ms apart, and
        // silence counts after 2 s, far apart also on a busy machine.
        let pace = Pace {
            silence: Duration::from_secs(2),
            ..PACE
        };
        let wire = frames(&[pong(0), tick(), pong(0), tick(), pong(0)]);
        assert!(matches!(
            obey_on(&mut Slow(&wire[..]), &mut battery, &mut clock, pace),
            Ok(Leave::Closed)
        ));
        // Orders keep coming, but no pong: 50 of them, 3 s at least.
        let wire = frames(&vec![tick(); 50]);
        assert!(matches!(
            obey_on(&mut Slow(&wire[..]), &mut battery, &mut clock, pace),
            Err(CaptainError::Silent(_))
        ));
        // Nothing at all comes: noticed all the same.
        assert!(matches!(
            obey_on(
                &mut Pause(&[], Duration::from_secs(3)),
                &mut battery,
                &mut clock,
                pace
            ),
            Err(CaptainError::Silent(_))
        ));
    }

    /// A reader that takes its time.
    struct Slow<'a>(&'a [u8]);

    impl Read for Slow<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            thread::sleep(Duration::from_millis(30));
            self.0.read(buf)
        }
    }

    /// A reader that gives its bytes at once, then waits before it ends.
    struct Pause<'a>(&'a [u8], Duration);

    impl Read for Pause<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.0.is_empty() {
                thread::sleep(self.1);
            }
            self.0.read(buf)
        }
    }
}
