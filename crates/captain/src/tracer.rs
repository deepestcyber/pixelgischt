//! The tracer (plan 0003, part 1): each sailor that logs in gets the display,
//! one test image and one sprite showing it, which then moves back and forth
//! across the display. The sprite gets a velocity; the tracer sends a `Move`
//! only where it turns, and the sailor moves it in between (part 4).
//!
//! It speaks the protocol of [`pixelgischt::protocol`]: answers pings, and
//! notices a sailor that falls silent.

use std::io::{self, BufReader, BufWriter, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use pixelgischt::protocol::{Order, ProtocolError, Report, VERSION, read_frame, write_frame};
use pixelgischt::{Image, test_pattern};

/// How often the tracer looks whether to stop, at most.
pub const TICK: Duration = Duration::from_millis(50);

/// Edge length of the test image, at most; smaller on small displays.
const SPRITE_SIZE: u32 = 64;

const IMAGE_ID: u32 = 1;
const SPRITE_ID: u32 = 1;

#[derive(Debug, thiserror::Error)]
pub enum TracerError {
    #[error("talking to the sailor: {0}")]
    Protocol(#[from] ProtocolError),
    #[error("the sailor did not start with Hello")]
    NoHello,
    #[error("the sailor speaks protocol version {0}")]
    Version(u32),
    #[error("the sailor said Hello again")]
    HelloAgain,
    #[error("the sailor fell silent")]
    Silent,
}

impl From<io::Error> for TracerError {
    fn from(e: io::Error) -> TracerError {
        TracerError::Protocol(e.into())
    }
}

/// What every sailor is told.
#[derive(Clone, Debug)]
pub struct Tracer {
    pub display: String,
    pub size: (u32, u32),
    /// Pixels per second.
    pub speed: u32,
    /// How often the tracer looks whether to stop, at most.
    pub tick: Duration,
    /// The captain's clock starts here.
    pub clock: Instant,
    /// How long a sailor may be silent:
    /// [`SILENCE`](pixelgischt::protocol::SILENCE), shorter in tests.
    pub silence: Duration,
}

impl Tracer {
    /// The test image for this display.
    pub fn image(&self) -> Image {
        let edge = |side: u32| SPRITE_SIZE.min(side / 4).max(1);
        test_pattern(edge(self.size.0), edge(self.size.1))
    }

    /// Where the sprite is after `elapsed`: moving right from the left edge,
    /// back at the right edge, and so on, vertically centred.
    pub fn position(&self, image: &Image, elapsed: Duration) -> (i32, i32) {
        let span = u64::from(self.size.0.saturating_sub(image.width()));
        let y = self.size.1.saturating_sub(image.height()) / 2;
        let y = i32::try_from(y).expect("display height fits i32");
        if span == 0 {
            return (0, y);
        }
        let travelled = elapsed.as_millis() * u128::from(self.speed) / 1000;
        let along = u64::try_from(travelled % u128::from(2 * span)).expect("below 2 × span");
        let x = if along <= span {
            along
        } else {
            2 * span - along
        };
        (i32::try_from(x).expect("display width fits i32"), y)
    }

    /// Serves one sailor until `stop` is set, the sailor closes the
    /// connection, or it falls silent.
    pub fn command(&self, stream: TcpStream, stop: &AtomicBool) -> Result<(), TracerError> {
        stream.set_read_timeout(Some(self.silence))?;
        // Pongs and batches go out at once, not held back to fill a packet.
        stream.set_nodelay(true)?;
        let mut input = BufReader::new(stream.try_clone()?);
        let out = Mutex::new(BufWriter::new(stream.try_clone()?));
        match read_frame::<Report>(&mut input).map_err(silence)? {
            Some(Report::Hello { version, .. }) if version == VERSION => {}
            Some(Report::Hello { version, .. }) => {
                let reason = format!("protocol version {VERSION} only");
                let mut out = lock(&out);
                write_frame(&mut *out, &Order::Refused { reason })?;
                out.flush()?;
                return Err(TracerError::Version(version));
            }
            _ => return Err(TracerError::NoHello),
        }
        let image = self.image();
        let t0 = self.now();
        {
            let mut out = lock(&out);
            write_frame(
                &mut *out,
                &Order::Welcome {
                    display: self.display.clone(),
                    width: self.size.0,
                    height: self.size.1,
                },
            )?;
            write_frame(
                &mut *out,
                &Order::image(IMAGE_ID, std::slice::from_ref(&image))?,
            )?;
            let ((x, y), vx) = match self.leg(&image, 0) {
                Some((at, vx, _)) => (at, vx),
                None => (self.position(&image, Duration::ZERO), 0.0),
            };
            write_frame(
                &mut *out,
                &Order::Place {
                    sprite: SPRITE_ID,
                    image: IMAGE_ID,
                    frame: 0,
                    layer: 0,
                    x,
                    y,
                    vx,
                    vy: 0.0,
                    t: t0,
                },
            )?;
            write_frame(&mut *out, &Order::Tick { n: 0, t: t0 })?;
            out.flush()?;
        }
        let gone = AtomicBool::new(false);
        thread::scope(|scope| {
            let listener = scope.spawn(|| {
                let heard = self.listen(&mut input, &out);
                gone.store(true, Ordering::Relaxed);
                heard
            });
            let sailed = self.sail(&image, t0, &out, stop, &gone);
            // Ends the listener's read, should the sailor still be there.
            let _ = stream.shutdown(Shutdown::Both);
            let heard = listener.join().expect("the listener does not panic");
            sailed?;
            match heard {
                // Shut down from this side, the read fails: no news.
                Err(_) if stop.load(Ordering::Relaxed) => Ok(()),
                heard => heard,
            }
        })
    }

    /// Microseconds on the captain's clock.
    fn now(&self) -> u64 {
        u64::try_from(self.clock.elapsed().as_micros()).unwrap_or(u64::MAX)
    }

    /// Answers the sailor's pings until it closes the connection or falls
    /// silent.
    fn listen(
        &self,
        input: &mut impl io::Read,
        out: &Mutex<impl Write>,
    ) -> Result<(), TracerError> {
        loop {
            match read_frame::<Report>(input).map_err(silence)? {
                None => return Ok(()),
                Some(Report::Ping { sent }) => {
                    let mut out = lock(out);
                    write_frame(
                        &mut *out,
                        &Order::Pong {
                            sent,
                            time: self.now(),
                        },
                    )?;
                    out.flush()?;
                }
                Some(Report::Hello { .. }) => return Err(TracerError::HelloAgain),
            }
        }
    }

    /// Leg `k` of the sprite's way back and forth: where it starts, the
    /// velocity along x, and how long it takes. Even legs go right from the
    /// left edge, odd ones back. `None` if the sprite stands still.
    pub fn leg(&self, image: &Image, k: u64) -> Option<((i32, i32), f32, Duration)> {
        let span = self.size.0.saturating_sub(image.width());
        if span == 0 || self.speed == 0 {
            return None;
        }
        let (_, y) = self.position(image, Duration::ZERO);
        let lasts = Duration::from_secs(u64::from(span)) / self.speed;
        let speed = self.speed as f32;
        let span = i32::try_from(span).expect("display width fits i32");
        Some(if k.is_multiple_of(2) {
            ((0, y), speed, lasts)
        } else {
            ((span, y), -speed, lasts)
        })
    }

    /// Turns the sprite at the end of each leg, one batch per turn, until
    /// `stop` is set or the sailor is `gone`. The first leg started at `t0`
    /// with the sprite's `Place`; the sailor moves it in between.
    fn sail(
        &self,
        image: &Image,
        t0: u64,
        out: &Mutex<impl Write>,
        stop: &AtomicBool,
        gone: &AtomicBool,
    ) -> Result<(), TracerError> {
        let start = self.clock + Duration::from_micros(t0);
        let mut since = Duration::ZERO;
        for k in 1.. {
            let Some((_, _, lasts)) = self.leg(image, k - 1) else {
                break;
            };
            since += lasts;
            // Naps, to notice stopping.
            while Instant::now() < start + since {
                if stop.load(Ordering::Relaxed) || gone.load(Ordering::Relaxed) {
                    return Ok(());
                }
                thread::sleep(
                    self.tick
                        .min((start + since).saturating_duration_since(Instant::now())),
                );
            }
            let ((x, y), vx, _) = self.leg(image, k).expect("legs go on");
            // When the turn is due, even if this is late.
            let t = t0 + u64::try_from(since.as_micros()).expect("fits u64");
            let mut out = lock(out);
            write_frame(
                &mut *out,
                &Order::Move {
                    sprite: SPRITE_ID,
                    x,
                    y,
                    vx,
                    vy: 0.0,
                    t,
                },
            )?;
            write_frame(
                &mut *out,
                &Order::Tick {
                    n: k,
                    t: self.now(),
                },
            )?;
            out.flush()?;
        }
        // Standing still: nothing to do until the end.
        while !stop.load(Ordering::Relaxed) && !gone.load(Ordering::Relaxed) {
            thread::sleep(self.tick);
        }
        Ok(())
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A writer stays usable after a panic elsewhere.
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// A read that timed out means the sailor fell silent.
fn silence(e: ProtocolError) -> TracerError {
    match e {
        ProtocolError::Io(io)
            if matches!(
                io.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            ) =>
        {
            TracerError::Silent
        }
        e => TracerError::Protocol(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::Arc;

    fn tracer(width: u32, height: u32, speed: u32) -> Tracer {
        Tracer {
            display: "wall:1337".into(),
            size: (width, height),
            speed,
            tick: Duration::from_millis(1),
            clock: Instant::now(),
            silence: Duration::from_millis(200),
        }
    }

    /// Runs `tracer` for one sailor on a local connection; returns the
    /// sailor's end of it and the tracer's thread.
    fn serve(
        tracer: Tracer,
        stop: Arc<AtomicBool>,
    ) -> (TcpStream, thread::JoinHandle<Result<(), TracerError>>) {
        let harbour = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = harbour.local_addr().unwrap();
        let handle = thread::spawn(move || {
            let (stream, _) = harbour.accept().unwrap();
            tracer.command(stream, &stop)
        });
        let sailor = TcpStream::connect(addr).unwrap();
        sailor
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        (sailor, handle)
    }

    fn hello(sailor: &mut TcpStream, version: u32) {
        write_frame(sailor, &Report::Hello { version, seed: 1 }).unwrap();
    }

    fn next(sailor: &mut TcpStream) -> Order {
        read_frame(sailor).unwrap().unwrap()
    }

    #[test]
    fn welcomes_a_sailor_and_moves_its_sprite() {
        let stop = Arc::new(AtomicBool::new(false));
        let (mut sailor, handle) = serve(tracer(100, 40, 1000), Arc::clone(&stop));
        hello(&mut sailor, VERSION);
        assert!(matches!(
            next(&mut sailor),
            Order::Welcome {
                width: 100,
                height: 40,
                ..
            }
        ));
        assert!(matches!(
            next(&mut sailor),
            Order::Image {
                id: IMAGE_ID,
                frames: 1,
                ..
            }
        ));
        // 25 px wide on a display of 100: 75 px each way, 75 ms at 1000 px/s.
        let Order::Place {
            sprite: SPRITE_ID,
            image: IMAGE_ID,
            x: 0,
            y: 15,
            vx: 1000.0,
            vy: 0.0,
            t: t0,
            ..
        } = next(&mut sailor)
        else {
            panic!("no Place");
        };
        assert_eq!(next(&mut sailor), Order::Tick { n: 0, t: t0 });
        assert_eq!(
            next(&mut sailor),
            Order::Move {
                sprite: SPRITE_ID,
                x: 75,
                y: 15,
                vx: -1000.0,
                vy: 0.0,
                t: t0 + 75_000
            }
        );
        assert!(matches!(next(&mut sailor), Order::Tick { n: 1, .. }));
        assert!(matches!(
            next(&mut sailor),
            Order::Move { x: 0, vx: 1000.0, t, .. } if t == t0 + 150_000
        ));
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap().unwrap();
    }

    #[test]
    fn legs_go_back_and_forth() {
        let moving = tracer(100, 40, 50);
        let image = moving.image();
        let lasts = Duration::from_millis(1500);
        assert_eq!(moving.leg(&image, 0), Some(((0, 15), 50.0, lasts)));
        assert_eq!(moving.leg(&image, 1), Some(((75, 15), -50.0, lasts)));
        assert_eq!(moving.leg(&image, 2), Some(((0, 15), 50.0, lasts)));
        // Where the legs meet, the bouncing position agrees.
        assert_eq!(moving.position(&image, lasts), (75, 15));
        assert_eq!(moving.leg(&image, 3).unwrap().0, (75, 15));
        assert_eq!(tracer(100, 40, 0).leg(&image, 0), None);
        let wide = tracer(1, 1, 50);
        assert_eq!(wide.leg(&wide.image(), 0), None);
    }

    #[test]
    fn answers_pings() {
        let stop = Arc::new(AtomicBool::new(false));
        // Standing still: nothing but answers after the start.
        let (mut sailor, handle) = serve(tracer(100, 40, 0), Arc::clone(&stop));
        hello(&mut sailor, VERSION);
        for _ in 0..4 {
            next(&mut sailor);
        }
        write_frame(&mut sailor, &Report::Ping { sent: 77 }).unwrap();
        assert!(matches!(next(&mut sailor), Order::Pong { sent: 77, .. }));
        // The sailor closes: the tracer is done, without error.
        drop(sailor);
        handle.join().unwrap().unwrap();
    }

    #[test]
    fn refuses_other_versions() {
        let stop = Arc::new(AtomicBool::new(false));
        let (mut sailor, handle) = serve(tracer(100, 40, 0), stop);
        hello(&mut sailor, VERSION + 1);
        assert!(matches!(next(&mut sailor), Order::Refused { .. }));
        assert!(matches!(
            handle.join().unwrap(),
            Err(TracerError::Version(v)) if v == VERSION + 1
        ));
    }

    #[test]
    fn notices_a_silent_sailor() {
        let stop = Arc::new(AtomicBool::new(false));
        let (mut sailor, handle) = serve(tracer(100, 40, 0), Arc::clone(&stop));
        hello(&mut sailor, VERSION);
        // No pings: after 200 ms the sailor counts as gone.
        assert!(matches!(handle.join().unwrap(), Err(TracerError::Silent)));
        // Without a word at all, too.
        let (_sailor, handle) = serve(tracer(100, 40, 0), stop);
        assert!(matches!(handle.join().unwrap(), Err(TracerError::Silent)));
    }

    #[test]
    fn a_second_hello_or_garbage_ends_the_connection() {
        let stop = Arc::new(AtomicBool::new(false));
        let (mut sailor, handle) = serve(tracer(100, 40, 0), Arc::clone(&stop));
        hello(&mut sailor, VERSION);
        hello(&mut sailor, VERSION);
        assert!(matches!(
            handle.join().unwrap(),
            Err(TracerError::HelloAgain)
        ));
        let (mut sailor, handle) = serve(tracer(100, 40, 0), stop);
        sailor.write_all(&[1, 0, 0, 0, 9]).unwrap();
        assert!(matches!(
            handle.join().unwrap(),
            Err(TracerError::NoHello) | Err(TracerError::Protocol(_))
        ));
    }

    #[test]
    fn the_image_fits_the_display() {
        assert_eq!(tracer(1920, 1080, 0).image().width(), 64);
        let small = tracer(64, 48, 0).image();
        assert_eq!((small.width(), small.height()), (16, 12));
        assert_eq!(tracer(2, 2, 0).image().width(), 1);
    }

    #[test]
    fn moves_back_and_forth() {
        let t = tracer(110, 50, 100);
        let image = t.image(); // 27 × 12: span 83, y 19
        let at = |ms| t.position(&image, Duration::from_millis(ms)).0;
        assert_eq!(t.position(&image, Duration::ZERO), (0, 19));
        assert_eq!(at(500), 50);
        assert_eq!(at(830), 83);
        assert_eq!(at(1000), 66);
        assert_eq!(at(1660), 0);
        assert_eq!(at(1700), 4);
    }

    #[test]
    fn stands_still_without_speed_or_room() {
        let t = tracer(100, 50, 0);
        assert_eq!(t.position(&t.image(), Duration::from_secs(5)).0, 0);
        let t = tracer(1, 1, 100);
        assert_eq!(t.position(&t.image(), Duration::from_secs(5)), (0, 0));
    }
}
