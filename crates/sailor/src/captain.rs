//! Following the captain: logging in, then carrying out its orders, in the
//! protocol of [`pixelgischt::protocol`] (`docs/protocol.md`).
//!
//! Trajectories, layers, animations and expiry are taken in but not carried
//! out yet: sprites stand where they are placed or moved (plan 0003,
//! part 4). Pongs show that the captain is still there and set the
//! sailor's [`Clock`].

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use pixelgischt::Image;
use pixelgischt::protocol::{
    self, Order, PING_INTERVAL, ProtocolError, Report, VERSION, read_frame, write_frame,
};

use crate::battery::Battery;
use crate::clock::Clock;
use crate::fleet::Fleet;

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
    #[error("no Pong from the captain for {0:?}")]
    Silent(Duration),
    #[error("the captain answered a ping sent at {sent} µs, after it came back at {received} µs")]
    BadPong { sent: u64, received: u64 },
}

/// Where the display is and its size, as the captain says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Station {
    pub display: String,
    pub size: (u32, u32),
}

/// Logs in: says hello with `seed` and reads the captain's answer.
pub fn login(
    input: &mut impl Read,
    out: &mut impl Write,
    seed: u64,
) -> Result<Station, CaptainError> {
    write_frame(
        out,
        &Report::Hello {
            version: VERSION,
            seed,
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

/// Sends a [`BURST`] of pings, then one every [`PING_INTERVAL`], with the
/// time since `clock`, until `stop` is set or writing fails.
pub fn ping(out: &mut impl Write, clock: Instant, stop: &AtomicBool) -> Result<(), ProtocolError> {
    let mut sent = 0;
    while !stop.load(Ordering::Relaxed) {
        write_frame(
            out,
            &Report::Ping {
                sent: micros(clock),
            },
        )?;
        out.flush()?;
        sent += 1;
        let gap = if sent < BURST {
            BURST_GAP
        } else {
            PING_INTERVAL
        };
        // Short naps, so stopping does not wait a whole interval.
        let next = Instant::now() + gap;
        while Instant::now() < next && !stop.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(20));
        }
    }
    Ok(())
}

/// A sprite as the captain placed it.
#[derive(Clone, Copy, Debug)]
struct Placed {
    image: u32,
    /// Its battery index.
    slot: usize,
}

/// What the captain has sent so far: images by id, and which battery slot
/// each sprite is.
#[derive(Debug, Default)]
pub struct Orders {
    /// The frames of each image.
    images: HashMap<u32, Vec<Image>>,
    sprites: HashMap<u32, Placed>,
    /// Battery slots of removed sprites, for the next new one.
    free: Vec<usize>,
}

impl Orders {
    /// Carries out one order. Changes reach the display only with
    /// [`Order::Tick`].
    pub fn carry_out(
        &mut self,
        order: Order,
        battery: &mut Battery,
        fleet: &Fleet,
    ) -> Result<(), CaptainError> {
        match order {
            Order::Welcome { .. } => return Err(CaptainError::WelcomeAgain),
            Order::Refused { reason } => return Err(CaptainError::Refused(reason)),
            // Answers to pings: see `obey`.
            Order::Pong { .. } => {}
            Order::Image {
                id,
                width,
                height,
                frames,
                pixels,
            } => {
                let frames = protocol::frames(width, height, frames, &pixels)?;
                self.images.insert(id, frames);
            }
            Order::Forget { id } => {
                if self.sprites.values().any(|p| p.image == id) {
                    return Err(CaptainError::ImageInUse(id));
                }
                self.images
                    .remove(&id)
                    .ok_or(CaptainError::UnknownImage(id))?;
            }
            // Layer, velocity and time: part 4.
            Order::Place {
                sprite,
                image,
                frame,
                x,
                y,
                ..
            } => {
                let picture = self.frame(image, frame)?.clone();
                let reused = self
                    .sprites
                    .get(&sprite)
                    .map(|placed| placed.slot)
                    .or_else(|| self.free.pop());
                let slot = match reused {
                    Some(slot) => {
                        battery.show(slot, picture, x, y);
                        slot
                    }
                    None => battery.add(picture, x, y),
                };
                self.sprites.insert(sprite, Placed { image, slot });
            }
            Order::Move { sprite, x, y, .. } => {
                let placed = self.sprite(sprite)?;
                battery.place(placed.slot, x, y);
            }
            Order::Frame { sprite, frame } => {
                let placed = self.sprite(sprite)?;
                let picture = self.frame(placed.image, frame)?.clone();
                let (_, at) = battery.sprite(placed.slot);
                let (x, y) = at.expect("a placed sprite is on the display");
                battery.show(placed.slot, picture, x, y);
            }
            // Part 4.
            Order::Animate { sprite, .. } | Order::Expire { sprite, .. } => {
                self.sprite(sprite)?;
            }
            Order::Remove { sprite } => {
                let placed = self.sprite(sprite)?;
                battery.remove(placed.slot);
                self.sprites.remove(&sprite);
                self.free.push(placed.slot);
            }
            Order::Tick { .. } => battery.publish(fleet),
        }
        Ok(())
    }

    /// Takes every sprite off the display and forgets every image, for a
    /// captain that is gone, so the next one starts afresh. The sprites'
    /// pixels join the wake, which goes out with the next publish. Their
    /// battery slots stay, for the next captain's sprites.
    pub fn abandon(&mut self, battery: &mut Battery) {
        for (_, placed) in self.sprites.drain() {
            battery.remove(placed.slot);
            self.free.push(placed.slot);
        }
        self.images.clear();
    }

    fn sprite(&self, sprite: u32) -> Result<Placed, CaptainError> {
        self.sprites
            .get(&sprite)
            .copied()
            .ok_or(CaptainError::UnknownSprite(sprite))
    }

    fn frame(&self, image: u32, frame: u32) -> Result<&Image, CaptainError> {
        self.images
            .get(&image)
            .ok_or(CaptainError::UnknownImage(image))?
            .get(frame as usize)
            .ok_or(CaptainError::UnknownFrame { image, frame })
    }
}

/// Carries out the captain's orders until it closes the connection, or
/// sends no [`Order::Pong`] for longer than `silence`
/// ([`SILENCE`](pixelgischt::protocol::SILENCE) but in
/// tests). `input` should time out reading after `silence` too, so a
/// captain that sends nothing at all is noticed as well.
///
/// What the captain ordered stays in `orders`, to
/// [`abandon`](Orders::abandon) once it is gone. Pongs go into `clock`,
/// whose own clock must be the one the pings were sent with.
pub fn obey(
    input: &mut impl Read,
    orders: &mut Orders,
    battery: &mut Battery,
    fleet: &Fleet,
    clock: &mut Clock,
    silence: Duration,
) -> Result<(), CaptainError> {
    let mut heard = Instant::now();
    loop {
        let Some(order) = read_frame(input)? else {
            return Ok(());
        };
        if let Order::Pong { sent, time } = order {
            heard = Instant::now();
            let received = clock.own();
            if !clock.sample(sent, time, received) {
                return Err(CaptainError::BadPong { sent, received });
            }
            report(clock);
        } else if heard.elapsed() > silence {
            return Err(CaptainError::Silent(heard.elapsed()));
        }
        orders.carry_out(order, battery, fleet)?;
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
        println!(
            "sailor: captain's clock is {} µs ahead, ± {} µs",
            estimate.offset,
            estimate.round_trip / 2
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battery::tests::{battery, columns, salvo, solid};
    use pixelgischt::protocol::{End, SILENCE};
    use pixelgischt::test_pattern;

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
        let station = login(&mut &frames(&[welcome()])[..], &mut sent, 42).unwrap();
        assert_eq!(
            read_frame::<Report>(&mut &sent[..]).unwrap(),
            Some(Report::Hello {
                version: VERSION,
                seed: 42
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
        let mut attempt = |orders: &[Order]| login(&mut &frames(orders)[..], &mut sink, 1);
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
            login(&mut &[1, 0, 0][..], &mut sink, 1),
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
        ping(&mut Once(&mut wire, &stop), clock, &stop).unwrap();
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
        ping(&mut noted, Instant::now(), &stop).unwrap();
        assert_eq!(noted.0.len(), BURST as usize);
        for gap in noted.0.windows(2).map(|w| w[1] - w[0]) {
            assert!(gap >= BURST_GAP && gap < PING_INTERVAL / 2, "{gap:?}");
        }
    }

    #[test]
    fn pongs_set_the_clock() {
        let mut battery = battery();
        let fleet = Fleet::new(battery.broadsides());
        let mut clock = Clock::new(Instant::now());
        let wire = frames(&[Order::Pong {
            sent: 0,
            time: 5_000_000_000,
        }]);
        obey(
            &mut &wire[..],
            &mut Orders::default(),
            &mut battery,
            &fleet,
            &mut clock,
            SILENCE,
        )
        .unwrap();
        assert_eq!(clock.taken(), 1);
        assert!(clock.captain_now().unwrap() > 5_000_000_000);

        // An answer to a ping not yet sent.
        let wire = frames(&[Order::Pong {
            sent: u64::MAX,
            time: 0,
        }]);
        assert!(matches!(
            obey(
                &mut &wire[..],
                &mut Orders::default(),
                &mut battery,
                &fleet,
                &mut clock,
                SILENCE,
            ),
            Err(CaptainError::BadPong { sent: u64::MAX, .. })
        ));
        assert_eq!(clock.taken(), 1);
    }

    #[test]
    fn obeys_until_the_captain_closes() {
        // The test battery holds two sprites already; the captain's come after.
        let mut battery = battery();
        let fleet = Fleet::new(battery.broadsides());
        let wire = frames(&[
            image(1, &[solid(2, 1)]),
            place(7, 1, 0, 10),
            Order::Tick { n: 1, t: 0 },
            Order::Pong { sent: 0, time: 0 },
            Order::Move {
                sprite: 7,
                x: 12,
                y: 0,
                vx: 0.0,
                vy: 0.0,
                t: 0,
            },
        ]);
        obey(
            &mut &wire[..],
            &mut Orders::default(),
            &mut battery,
            &fleet,
            &mut Clock::new(Instant::now()),
            SILENCE,
        )
        .unwrap();
        assert_eq!(battery.len(), 3);
        assert_eq!(battery.sprite(2).1, Some((12, 0)));
        // The move came after the last tick: not published.
        assert_eq!(columns(&fleet.load().1[2]), [10, 11]);
    }

    #[test]
    fn sprites_are_placed_changed_and_removed() {
        let mut battery = battery();
        let fleet = Fleet::new(battery.broadsides());
        let mut orders = Orders::default();
        let mut run = |order, battery: &mut Battery| orders.carry_out(order, battery, &fleet);
        run(image(1, &[test_pattern(1, 1)]), &mut battery).unwrap();
        run(
            image(2, &[test_pattern(2, 1), test_pattern(2, 1), solid(2, 1)]),
            &mut battery,
        )
        .unwrap();
        run(place(5, 1, 0, 3), &mut battery).unwrap();
        assert_eq!((battery.len(), battery.sprite(2).1), (3, Some((3, 0))));
        // Placed again, with another image: the same slot.
        run(place(5, 2, 0, 8), &mut battery).unwrap();
        assert_eq!(battery.len(), 3);
        assert_eq!(battery.sprite(2), (&test_pattern(2, 1), Some((8, 0))));
        run(
            Order::Frame {
                sprite: 5,
                frame: 2,
            },
            &mut battery,
        )
        .unwrap();
        assert_eq!(battery.sprite(2), (&solid(2, 1), Some((8, 0))));
        // Taken in, carried out in part 4.
        run(
            Order::Animate {
                sprite: 5,
                t: 0,
                fps: 10.0,
                end: End::Hold,
            },
            &mut battery,
        )
        .unwrap();
        run(Order::Expire { sprite: 5, t: 0 }, &mut battery).unwrap();
        run(Order::Remove { sprite: 5 }, &mut battery).unwrap();
        assert_eq!(battery.sprite(2).1, None);
        // A new sprite takes the free slot.
        run(place(6, 1, 0, 9), &mut battery).unwrap();
        assert_eq!((battery.len(), battery.sprite(2).1), (3, Some((9, 0))));
        // Forgetting an image no sprite shows.
        run(Order::Forget { id: 2 }, &mut battery).unwrap();
        assert!(matches!(
            run(place(7, 2, 0, 0), &mut battery),
            Err(CaptainError::UnknownImage(2))
        ));
    }

    #[test]
    fn abandoning_clears_the_display_for_the_next_captain() {
        let mut battery = battery();
        let fleet = Fleet::new(battery.broadsides());
        let mut orders = Orders::default();
        let run = |order, orders: &mut Orders, battery: &mut Battery| {
            orders.carry_out(order, battery, &fleet)
        };
        run(image(1, &[solid(2, 1)]), &mut orders, &mut battery).unwrap();
        run(place(5, 1, 0, 10), &mut orders, &mut battery).unwrap();
        run(place(6, 1, 0, 14), &mut orders, &mut battery).unwrap();
        run(Order::Tick { n: 1, t: 0 }, &mut orders, &mut battery).unwrap();
        // Placed after the last tick, so never on the display; cleared all
        // the same.
        run(place(7, 1, 0, 17), &mut orders, &mut battery).unwrap();

        orders.abandon(&mut battery);
        let mut wake = salvo(&mut battery, &fleet);
        wake.sort_unstable();
        assert_eq!(wake, [(10, 0), (11, 0), (14, 0), (15, 0), (17, 0), (18, 0)]);
        for slot in 2..5 {
            assert_eq!(battery.sprite(slot).1, None);
            assert!(columns(&fleet.load().1[slot]).is_empty());
        }

        // The next captain starts afresh, in the slots left free.
        assert!(matches!(
            run(Order::Remove { sprite: 5 }, &mut orders, &mut battery),
            Err(CaptainError::UnknownSprite(5))
        ));
        assert!(matches!(
            run(place(5, 1, 0, 0), &mut orders, &mut battery),
            Err(CaptainError::UnknownImage(1))
        ));
        run(image(1, &[solid(1, 1)]), &mut orders, &mut battery).unwrap();
        for sprite in 0..3 {
            run(place(sprite, 1, 0, 0), &mut orders, &mut battery).unwrap();
        }
        assert_eq!(battery.len(), 5);
    }

    #[test]
    fn bad_orders() {
        let mut battery = battery();
        let fleet = Fleet::new(battery.broadsides());
        let mut orders = Orders::default();
        let mut run = |order| orders.carry_out(order, &mut battery, &fleet);
        assert!(matches!(
            run(place(1, 3, 0, 0)),
            Err(CaptainError::UnknownImage(3))
        ));
        run(image(3, &[solid(1, 1)])).unwrap();
        assert!(matches!(
            run(place(1, 3, 1, 0)),
            Err(CaptainError::UnknownFrame { image: 3, frame: 1 })
        ));
        run(place(1, 3, 0, 0)).unwrap();
        assert!(matches!(
            run(Order::Forget { id: 3 }),
            Err(CaptainError::ImageInUse(3))
        ));
        assert!(matches!(
            run(Order::Forget { id: 4 }),
            Err(CaptainError::UnknownImage(4))
        ));
        for order in [
            Order::Remove { sprite: 9 },
            Order::Frame {
                sprite: 9,
                frame: 0,
            },
            Order::Expire { sprite: 9, t: 0 },
            Order::Move {
                sprite: 9,
                x: 0,
                y: 0,
                vx: 0.0,
                vy: 0.0,
                t: 0,
            },
        ] {
            assert!(matches!(run(order), Err(CaptainError::UnknownSprite(9))));
        }
        assert!(matches!(run(welcome()), Err(CaptainError::WelcomeAgain)));
        let wrong = Order::Image {
            id: 5,
            width: 2,
            height: 2,
            frames: 1,
            pixels: vec![0; 3],
        };
        assert!(matches!(
            run(wrong),
            Err(CaptainError::Protocol(ProtocolError::Image(_)))
        ));
        // A removed sprite is gone.
        run(Order::Remove { sprite: 1 }).unwrap();
        assert!(matches!(
            run(Order::Remove { sprite: 1 }),
            Err(CaptainError::UnknownSprite(1))
        ));
    }

    #[test]
    fn malformed_frames_end_obeying() {
        let mut battery = battery();
        let fleet = Fleet::new(battery.broadsides());
        assert!(matches!(
            obey(
                &mut &[1, 0, 0, 0, 200][..],
                &mut Orders::default(),
                &mut battery,
                &fleet,
                &mut Clock::new(Instant::now()),
                SILENCE
            ),
            Err(CaptainError::Protocol(ProtocolError::Decode(_)))
        ));
    }

    #[test]
    fn a_captain_without_pongs_counts_as_gone() {
        let mut battery = battery();
        let fleet = Fleet::new(battery.broadsides());
        // Each frame takes two reads, 60 ms; silence counts after 90 ms.
        let silence = Duration::from_millis(90);
        let tick = || Order::Tick { n: 1, t: 0 };
        let pong = || Order::Pong { sent: 0, time: 0 };
        let wire = frames(&[pong(), tick(), pong(), tick()]);
        assert!(matches!(
            obey(
                &mut Slow(&wire[..]),
                &mut Orders::default(),
                &mut battery,
                &fleet,
                &mut Clock::new(Instant::now()),
                silence
            ),
            Ok(())
        ));
        // Orders keep coming, but no pong.
        let wire = frames(&[tick(), tick()]);
        assert!(matches!(
            obey(
                &mut Slow(&wire[..]),
                &mut Orders::default(),
                &mut battery,
                &fleet,
                &mut Clock::new(Instant::now()),
                silence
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
}
