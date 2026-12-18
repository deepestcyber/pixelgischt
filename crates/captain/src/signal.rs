//! The signal (ADR 42, plan 0023 part 6): in dev mode, while no phone is
//! connected, the sailors draw the QR code of the dev route's page in the
//! middle of the display, over whatever runs, so that the author's phone
//! reads it off the screen. It goes with the first phone and comes back
//! with the last one gone; a new route, a new code; a display of another
//! size, a code of another size.

use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use gangway::dock::Phones;
use pixelgischt::protocol::Order;
use qrcodegen::{QrCode, QrCodeEcc};

use crate::crew::Crew;

/// The signal's image and sprite: ids no game reaches.
pub const SIGNAL: u32 = u32::MAX;

/// Over everything a game draws.
pub const LAYER: u16 = u16::MAX;

/// Light modules around the code.
const QUIET: u32 = 4;

/// The code takes at most this share of the display's shorter side, as a
/// fraction: big enough to read from afar, leaving the game around it.
const SHARE: (u32, u32) = (1, 2);

const DARK: [u8; 4] = [0, 0, 0, 255];
const LIGHT: [u8; 4] = [255, 255, 255, 255];

/// The QR code of `page` as an image for a display of `size`: its side
/// and its pixels, RGBA, each module a square of whole pixels, the quiet
/// zone light; none when it does not fit.
pub fn image(page: &str, size: (u32, u32)) -> Option<(u32, Vec<u8>)> {
    let code = QrCode::encode_text(page, QrCodeEcc::Medium).ok()?;
    let modules = u32::try_from(code.size()).ok()? + 2 * QUIET;
    let room = size.0.min(size.1) * SHARE.0 / SHARE.1;
    let scale = room / modules;
    if scale == 0 {
        return None;
    }
    let side = modules * scale;
    let mut pixels = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let module = |at: u32| (at / scale) as i32 - QUIET as i32;
            let dark = code.get_module(module(x), module(y));
            pixels.extend_from_slice(if dark { &DARK } else { &LIGHT });
        }
    }
    Some((side, pixels))
}

/// The orders that draw the code of `page` in the middle of a display of
/// `size` at time `t`; none when it does not fit.
pub fn orders(page: &str, size: (u32, u32), t: u64) -> Vec<Order> {
    let Some((side, pixels)) = image(page, size) else {
        return Vec::new();
    };
    vec![
        Order::Image {
            id: SIGNAL,
            width: side,
            height: side,
            frames: 1,
            pixels,
        },
        Order::Place {
            sprite: SIGNAL,
            image: SIGNAL,
            frame: 0,
            layer: LAYER,
            x: ((size.0 - side) / 2) as i32,
            y: ((size.1 - side) / 2) as i32,
            vx: 0.0,
            vy: 0.0,
            t,
            dark: false,
        },
    ]
}

/// The orders that take the code away.
pub fn away() -> Vec<Order> {
    vec![
        Order::Remove { sprite: SIGNAL },
        Order::Forget { id: SIGNAL },
    ]
}

/// The code shown: for which page, on a display of which size.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Shown {
    page: String,
    size: (u32, u32),
}

/// The signal of a captain in dev mode: the page of its dev route, once
/// opened, and the phones gangway holds.
#[derive(Debug, Default)]
pub struct Signal {
    /// None until gangway runs: no phone yet.
    phones: OnceLock<Arc<Phones>>,
    page: Mutex<Option<String>>,
    shown: Mutex<Option<Shown>>,
}

impl Signal {
    pub fn new() -> Signal {
        Signal::default()
    }

    /// The phones gangway holds, once it runs.
    pub fn watch(&self, phones: Arc<Phones>) {
        let _ = self.phones.set(phones);
    }

    /// How many phones are connected.
    fn phones(&self) -> usize {
        self.phones.get().map_or(0, |p| p.count())
    }

    /// The dev route's page, anew each time one is opened.
    pub fn page(&self, page: &str) {
        *lock(&self.page) = Some(page.to_string());
    }

    /// Draws the code, or takes it away, as is due now: shown while there
    /// is a page and no phone, drawn anew when the crew lost it (a clear
    /// between games, a sounding), when the page or the display changed.
    pub fn keep(&self, crew: &Crew) {
        let wanted = lock(&self.page)
            .clone()
            .filter(|_| self.phones() == 0)
            .map(|page| Shown {
                page,
                size: crew.station().size,
            });
        let held = crew.holds(SIGNAL);
        let mut shown = lock(&self.shown);
        let orders = match &wanted {
            Some(want) if !held || shown.as_ref() != Some(want) => {
                let mut orders = if held { away() } else { Vec::new() };
                orders.extend(orders_for(want, crew.now()));
                orders
            }
            None if held => away(),
            _ => return,
        };
        *shown = wanted;
        if !orders.is_empty() {
            crew.order(crew.last(), orders, &[]);
        }
    }
}

fn orders_for(shown: &Shown, t: u64) -> Vec<Order> {
    orders(&shown.page, shown.size, t)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Plain values: still usable after a panic elsewhere.
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crew::Station;
    use std::time::Instant;

    const PAGE: &str = "https://pg.deepcyber.de/dev/0123456789abcdef";

    fn crew(size: (u32, u32)) -> Crew {
        Crew::new(
            Instant::now(),
            Station {
                name: "drydock".into(),
                display: "127.0.0.1:1337".into(),
                size,
            },
        )
    }

    #[test]
    fn the_image_is_the_code_scaled_by_whole_pixels_in_its_quiet_zone() {
        let code = QrCode::encode_text(PAGE, QrCodeEcc::Medium).unwrap();
        let modules = code.size() as u32 + 2 * QUIET;
        let (side, pixels) = image(PAGE, (1920, 1080)).unwrap();
        // Half of 1080, in whole modules.
        let scale = 540 / modules;
        assert_eq!(side, modules * scale);
        assert_eq!(pixels.len() as u32, side * side * 4);
        let at = |x: u32, y: u32| {
            let i = ((y * side + x) * 4) as usize;
            pixels[i..i + 4] == DARK
        };
        for my in 0..modules {
            for mx in 0..modules {
                let dark = code.get_module(mx as i32 - QUIET as i32, my as i32 - QUIET as i32);
                // Every pixel of the module alike.
                for (dx, dy) in [(0, 0), (scale - 1, scale - 1)] {
                    assert_eq!(
                        at(mx * scale + dx, my * scale + dy),
                        dark,
                        "module {mx},{my}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_display_too_small_gets_none() {
        assert!(image(PAGE, (1920, 50)).is_none());
        assert!(orders(PAGE, (40, 40), 0).is_empty());
        assert!(image(PAGE, (160, 120)).is_some());
    }

    #[test]
    fn it_is_placed_in_the_middle_over_everything() {
        let orders = orders(PAGE, (1920, 1080), 7);
        let side = match &orders[0] {
            Order::Image {
                id, width, height, ..
            } => {
                assert_eq!((*id, width), (SIGNAL, height));
                *width
            }
            other => panic!("no image: {other:?}"),
        };
        assert_eq!(
            orders[1],
            Order::Place {
                sprite: SIGNAL,
                image: SIGNAL,
                frame: 0,
                layer: LAYER,
                x: ((1920 - side) / 2) as i32,
                y: ((1080 - side) / 2) as i32,
                vx: 0.0,
                vy: 0.0,
                t: 7,
                dark: false,
            }
        );
    }

    #[test]
    fn shown_while_no_phone_is_there_and_anew_for_a_new_page() {
        let crew = crew((640, 360));
        let phones = Phones::new();
        let signal = Signal::new();
        // No route yet: nothing.
        signal.keep(&crew);
        assert!(!crew.holds(SIGNAL));
        signal.page(PAGE);
        signal.keep(&crew);
        assert!(crew.holds(SIGNAL));
        // gangway runs.
        signal.watch(Arc::clone(&phones));
        signal.keep(&crew);
        assert!(crew.holds(SIGNAL));
        // A phone: it goes; the last one gone: it comes back.
        let held = phones.hold().unwrap();
        signal.keep(&crew);
        assert!(!crew.holds(SIGNAL));
        drop(held);
        signal.keep(&crew);
        assert!(crew.holds(SIGNAL));
        // Cleared between games: drawn anew.
        crew.order(crew.last() + 1, vec![Order::Clear], &[]);
        assert!(!crew.holds(SIGNAL));
        signal.keep(&crew);
        assert!(crew.holds(SIGNAL));
        // A new route: the new code.
        signal.page("https://pg.deepcyber.de/dev/fedcba9876543210");
        signal.keep(&crew);
        assert_eq!(
            *lock(&signal.shown),
            Some(Shown {
                page: "https://pg.deepcyber.de/dev/fedcba9876543210".into(),
                size: (640, 360),
            })
        );
        assert!(crew.holds(SIGNAL));
    }
}
