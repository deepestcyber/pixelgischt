//! The ensign (ADR 45, plan 0026 part 2): each display's join code, the QR
//! code that leads a phone to the display's page, `HARBOUR/d/NAME`, for the
//! figurehead to draw while nothing is played.
//!
//! harbour gives, with the displays, the template of an outside generator;
//! the captain fills it in for each display, at a third of the display's
//! shorter side, and fetches the PNG on a thread of its own: when the
//! displays or the template change, when it learns a display's size (it
//! surveys a display as the crew goes there), and every hour. It keeps the
//! last image of each display, in memory and in its state directory, so
//! that a restart without the generator still has it. Without any, a plain
//! code from qrcodegen stands in.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Cursor};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use pixelgischt::display::check_name;
use pixelgischt::game::JoinCode;
use pixelgischt::join;
use pixelgischt::load::read_png;
use pixelgischt::{Color, Image};
use qrcodegen::{QrCode, QrCodeEcc};

/// The narrowest image asked for, in pixels: a code any smaller does not
/// read from afar.
pub const MIN_WIDTH: u32 = 64;

/// The largest PNG taken from the generator.
pub const MAX_PNG: u64 = 1 << 20;

/// How long a fetch may take.
pub const TIMEOUT: Duration = Duration::from_secs(10);

/// How long an image is kept before it is fetched anew.
pub const REFRESH: Duration = Duration::from_secs(60 * 60);

/// How long after a failed fetch it is tried again.
pub const RETRY: Duration = Duration::from_secs(5 * 60);

/// How often the thread looks whether a fetch is due, when nothing wakes
/// it before.
const LOOK: Duration = Duration::from_secs(30);

/// Light modules around the plain code.
const QUIET: i32 = 4;

/// What the figurehead shows on a display: its code, its page, and
/// whether the code is the plain one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Join {
    pub image: Image,
    pub url: String,
    pub plain: bool,
}

/// A fetch that is due: the image of display `display`, of size `size`,
/// from `url`, at most `width` pixels wide.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Due {
    pub display: String,
    pub url: String,
    pub width: u32,
    pub size: (u32, u32),
}

/// The last fetch of a display's image: from where, when, and whether it
/// was taken.
#[derive(Debug)]
struct Tried {
    url: String,
    at: Instant,
    taken: bool,
}

#[derive(Debug, Default)]
struct Flags {
    template: String,
    /// The displays harbour lists, by name; none until it does.
    displays: Vec<String>,
    /// Each display's size, as last surveyed.
    sizes: BTreeMap<String, (u32, u32)>,
    /// Each display's last image from the generator.
    images: BTreeMap<String, Image>,
    tried: BTreeMap<String, Tried>,
    /// Counts the changes that may make a fetch due, so that one made
    /// while the thread fetches is not missed.
    changes: u64,
}

/// The join codes of an installation's displays.
#[derive(Debug)]
pub struct Ensign {
    /// harbour's address, without a slash at the end.
    harbour: String,
    /// Where the images are kept across restarts; none for memory only.
    dir: Option<PathBuf>,
    /// In dev mode, the dev route's page, where every display's code
    /// leads (ADR 42).
    route: Mutex<Option<String>>,
    /// Seconds each display shows its code before the next one's turn,
    /// while nothing is played; 0 for no turns.
    rotate: AtomicU32,
    flags: Mutex<Flags>,
    /// Wakes the thread that fetches.
    wake: Condvar,
}

impl Ensign {
    /// The join codes of the displays at harbour `harbour`, the images
    /// kept in `dir`, read from there now.
    pub fn new(harbour: &str, dir: Option<PathBuf>) -> Ensign {
        let images = dir.as_deref().map(read_kept).unwrap_or_default();
        Ensign {
            harbour: harbour.trim_end_matches('/').to_string(),
            dir,
            route: Mutex::new(None),
            rotate: AtomicU32::new(join::DEFAULT_ROTATE),
            flags: Mutex::new(Flags {
                images,
                ..Flags::default()
            }),
            wake: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Flags> {
        // Plain data: still usable after a panic elsewhere.
        self.flags.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The page of display `display`, where its code leads: harbour's
    /// page of the display, or in dev mode the dev route's.
    pub fn url(&self, display: &str) -> String {
        let route = self.route.lock().unwrap_or_else(|e| e.into_inner());
        match &*route {
            Some(page) => page.clone(),
            None => format!("{}/d/{display}", self.harbour),
        }
    }

    /// In dev mode: every display's code leads to `page`, the dev route's,
    /// anew each time one is opened.
    pub fn route(&self, page: &str) {
        *self.route.lock().unwrap_or_else(|e| e.into_inner()) = Some(page.to_string());
    }

    /// harbour lists `displays` with the generator's `template` (empty for
    /// none). A display no longer listed takes its image with it.
    pub fn chart(&self, displays: Vec<String>, template: &str) {
        let mut flags = self.lock();
        if flags.displays == displays && flags.template == template {
            return;
        }
        let gone: Vec<String> = flags
            .images
            .keys()
            .chain(flags.sizes.keys())
            .filter(|name| !displays.contains(name))
            .cloned()
            .collect();
        for name in &gone {
            flags.images.remove(name);
            flags.sizes.remove(name);
            flags.tried.remove(name);
            if let Some(dir) = &self.dir {
                let _ = fs::remove_file(kept(dir, name));
            }
        }
        flags.displays = displays;
        flags.template = template.to_string();
        flags.changes += 1;
        self.wake.notify_all();
    }

    /// harbour says each display shows its code `seconds` before the next
    /// one's turn.
    pub fn set_rotate(&self, seconds: u32) {
        self.rotate.store(seconds, Ordering::Relaxed);
    }

    /// How long each display shows its code before the next one's turn;
    /// zero for no turns.
    pub fn rotate(&self) -> Duration {
        Duration::from_secs(u64::from(self.rotate.load(Ordering::Relaxed)))
    }

    /// Display `display` is of size `size`, as surveyed now.
    pub fn sized(&self, display: &str, size: (u32, u32)) {
        let mut flags = self.lock();
        if flags.sizes.get(display) != Some(&size) {
            flags.sizes.insert(display.to_string(), size);
            flags.changes += 1;
            self.wake.notify_all();
        }
    }

    /// The code of display `display`: its last image from the generator,
    /// else a plain one; none only when no code holds its page.
    pub fn join(&self, display: &str) -> Option<Join> {
        let url = self.url(display);
        let (image, plain) = match self.lock().images.get(display) {
            Some(image) => (image.clone(), false),
            None => (plain(&url)?, true),
        };
        Some(Join { image, url, plain })
    }

    /// The code of display `display` as the figurehead gets it.
    pub fn code(&self, display: &str) -> Option<JoinCode> {
        let Join { image, url, plain } = self.join(display)?;
        Some(JoinCode {
            display: display.to_string(),
            url,
            plain,
            width: image.width(),
            height: image.height(),
            rgba: image.to_rgba(),
        })
    }

    /// The fetches due at `now`: of each listed display of known size,
    /// with a template, never fetched from its address as it is now, or
    /// last taken [`REFRESH`] ago, or last failed [`RETRY`] ago.
    pub fn due(&self, now: Instant) -> Vec<Due> {
        let flags = self.lock();
        if flags.template.is_empty() {
            return Vec::new();
        }
        flags
            .displays
            .iter()
            .filter_map(|name| {
                let size = *flags.sizes.get(name)?;
                let width = width(size);
                let url = join::fill(&flags.template, &self.url(name), name, width);
                let due = match flags.tried.get(name) {
                    None => true,
                    Some(tried) if tried.url != url => true,
                    Some(tried) => {
                        let wait = if tried.taken { REFRESH } else { RETRY };
                        now.saturating_duration_since(tried.at) >= wait
                    }
                };
                due.then(|| Due {
                    display: name.clone(),
                    url,
                    width,
                    size,
                })
            })
            .collect()
    }

    /// What fetching `due` at `now` brought: the image is taken if it is a
    /// PNG of at most [`MAX_PNG`] bytes, no wider than asked and no larger
    /// than the display, and the display's address is still the one
    /// fetched from; else the last image stays. Its size, or why not.
    pub fn take(
        &self,
        due: &Due,
        fetched: Result<Vec<u8>, String>,
        now: Instant,
    ) -> Result<(u32, u32), String> {
        let checked = fetched.and_then(|bytes| check(&bytes, due).map(|image| (image, bytes)));
        let mut flags = self.lock();
        let current = !flags.template.is_empty()
            && flags.displays.contains(&due.display)
            && flags.sizes.get(&due.display) == Some(&due.size);
        if !current {
            return Err("the display or the template changed meanwhile".into());
        }
        flags.tried.insert(
            due.display.clone(),
            Tried {
                url: due.url.clone(),
                at: now,
                taken: checked.is_ok(),
            },
        );
        let (image, bytes) = checked?;
        let size = (image.width(), image.height());
        flags.images.insert(due.display.clone(), image);
        drop(flags);
        if let Some(dir) = &self.dir
            && let Err(e) = keep(dir, &due.display, &bytes)
        {
            eprintln!(
                "captain: keeping the join code of display {:?} in {}: {e}",
                due.display,
                dir.display()
            );
        }
        Ok(size)
    }

    /// Fetches the images as they are due, with `fetch`, until `stop` is
    /// set.
    pub fn run(&self, fetch: &dyn Fn(&str) -> Result<Vec<u8>, String>, stop: &AtomicBool) {
        while !stop.load(Ordering::Relaxed) {
            let seen = self.lock().changes;
            for due in self.due(Instant::now()) {
                let fetched = fetch(&due.url);
                match self.take(&due, fetched, Instant::now()) {
                    Ok((width, height)) => println!(
                        "captain: the join code of display {:?} came from the generator, \
                         {width}x{height}",
                        due.display
                    ),
                    Err(e) => eprintln!(
                        "captain: the join code of display {:?} from {}: {e}",
                        due.display, due.url
                    ),
                }
            }
            // Woken by a change, or looking anew after a while; in short
            // naps, so that stopping does not wait.
            let deadline = Instant::now() + LOOK;
            let mut flags = self.lock();
            while flags.changes == seen
                && !stop.load(Ordering::Relaxed)
                && Instant::now() < deadline
            {
                flags = self
                    .wake
                    .wait_timeout(flags, Duration::from_millis(500))
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
        }
    }
}

/// The width asked of the generator for a display of `size`: a third of
/// its shorter side, at least [`MIN_WIDTH`].
pub fn width(size: (u32, u32)) -> u32 {
    (size.0.min(size.1) / 3).max(MIN_WIDTH)
}

/// The image in `bytes`, if it may stand for the display `due` was for.
fn check(bytes: &[u8], due: &Due) -> Result<Image, String> {
    if bytes.len() as u64 > MAX_PNG {
        return Err(format!("larger than {MAX_PNG} bytes"));
    }
    let image = read_png(Cursor::new(bytes)).map_err(|e| format!("no PNG: {e}"))?;
    let (width, height) = (image.width(), image.height());
    if width > due.width {
        return Err(format!("{width} pixels wide, {} asked for", due.width));
    }
    if width > due.size.0 || height > due.size.1 {
        return Err(format!(
            "{width}x{height}, larger than the display, {}x{}",
            due.size.0, due.size.1
        ));
    }
    Ok(image)
}

/// The plain code of `url`: one pixel a module, dark on light, with the
/// quiet zone; none when no code holds it.
pub fn plain(url: &str) -> Option<Image> {
    let code = QrCode::encode_text(url, QrCodeEcc::Medium).ok()?;
    let side = code.size() + 2 * QUIET;
    let pixels = (0..side)
        .flat_map(|y| (0..side).map(move |x| (x, y)))
        .map(|(x, y)| {
            let dark = code.get_module(x - QUIET, y - QUIET);
            Some(if dark {
                Color::BLACK
            } else {
                Color::from_rgb(255, 255, 255)
            })
        })
        .collect();
    let side = u32::try_from(side).ok()?;
    Image::new(side, side, pixels).ok()
}

/// Fetches from the generator: the body of a 200 at `url`, within
/// [`MAX_PNG`] and [`TIMEOUT`].
pub fn fetcher() -> impl Fn(&str) -> Result<Vec<u8>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .http_status_as_error(false)
        .build()
        .into();
    move |url| {
        let mut response = agent.get(url).call().map_err(|e| e.to_string())?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(format!("the generator answered {status}"));
        }
        response
            .body_mut()
            .with_config()
            .limit(MAX_PNG)
            .read_to_vec()
            .map_err(|e| match e {
                ureq::Error::BodyExceedsLimit(_) => format!("larger than {MAX_PNG} bytes"),
                e => e.to_string(),
            })
    }
}

/// Where display `name`'s image is kept in `dir`.
fn kept(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.png"))
}

/// Keeps display `name`'s image, `bytes`, in `dir`: whole or not at all.
fn keep(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let path = kept(dir, name);
    let part = dir.join(format!("{name}.png.part"));
    fs::write(&part, bytes)?;
    fs::rename(&part, &path)
}

/// The images kept in `dir`, by display; what is not a display's PNG is
/// left alone.
fn read_kept(dir: &Path) -> BTreeMap<String, Image> {
    let Ok(entries) = fs::read_dir(dir) else {
        return BTreeMap::new();
    };
    entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            let name = path
                .file_name()?
                .to_str()?
                .strip_suffix(".png")?
                .to_string();
            check_name(&name).ok()?;
            let bytes = fs::read(&path).ok()?;
            if bytes.len() as u64 > MAX_PNG {
                return None;
            }
            let image = read_png(Cursor::new(bytes)).ok()?;
            Some((name, image))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::thread;

    const HARBOUR: &str = "https://harbour.example/";
    const TEMPLATE: &str =
        "https://qr.example/render.png?content={url}&text={display}&width={width}";

    /// A PNG of `width` × `height`, all of `rgb`.
    fn png(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, width, height);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            let data: Vec<u8> = (0..width * height).flat_map(|_| rgb).collect();
            writer.write_image_data(&data).unwrap();
        }
        out
    }

    /// A directory of its own for test `name`, empty.
    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("captain-ensign-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    /// An ensign with hall (640 × 360) and foyer listed, the template set
    /// and hall's size known.
    fn charted(dir: Option<PathBuf>) -> Ensign {
        let ensign = Ensign::new(HARBOUR, dir);
        ensign.chart(vec!["hall".into(), "foyer".into()], TEMPLATE);
        ensign.sized("hall", (640, 360));
        ensign
    }

    fn hall(ensign: &Ensign, now: Instant) -> Due {
        ensign
            .due(now)
            .into_iter()
            .find(|d| d.display == "hall")
            .expect("hall due")
    }

    #[test]
    fn the_width_is_a_third_of_the_shorter_side_and_64_at_least() {
        assert_eq!(width((1920, 1080)), 360);
        assert_eq!(width((640, 360)), 120);
        assert_eq!(width((360, 640)), 120);
        assert_eq!(width((120, 96)), 64);
        assert_eq!(width((10, 10)), 64);
    }

    #[test]
    fn a_display_of_known_size_is_due_with_the_template_filled_in() {
        let ensign = Ensign::new(HARBOUR, None);
        let now = Instant::now();
        // Nothing listed, no template: nothing due.
        ensign.sized("hall", (640, 360));
        assert!(ensign.due(now).is_empty());
        ensign.chart(vec!["hall".into(), "foyer".into()], "");
        assert!(ensign.due(now).is_empty());
        // With a template: hall, whose size is known; foyer is not yet.
        ensign.chart(vec!["hall".into(), "foyer".into()], TEMPLATE);
        assert_eq!(
            ensign.due(now),
            [Due {
                display: "hall".into(),
                url:
                    "https://qr.example/render.png?content=https%3A%2F%2Fharbour.example%2Fd%2Fhall\
                      &text=hall&width=120"
                        .into(),
                width: 120,
                size: (640, 360),
            }]
        );
        ensign.sized("foyer", (1920, 1080));
        let due = ensign.due(now);
        assert_eq!(due.len(), 2);
        assert_eq!((due[1].display.as_str(), due[1].width), ("foyer", 360));
    }

    #[test]
    fn an_image_is_fetched_anew_after_an_hour_a_change_or_a_failure() {
        let ensign = charted(None);
        let start = Instant::now();
        let due = hall(&ensign, start);
        assert_eq!(
            ensign.take(&due, Ok(png(120, 120, [0, 0, 0])), start),
            Ok((120, 120))
        );
        assert!(ensign.due(start).is_empty());
        assert!(
            ensign
                .due(start + REFRESH - Duration::from_secs(1))
                .is_empty()
        );
        assert_eq!(hall(&ensign, start + REFRESH), due);
        // A new size: a new width, fetched at once.
        ensign.sized("hall", (1920, 1080));
        let bigger = hall(&ensign, start);
        assert_eq!(bigger.width, 360);
        // Failed: tried again after a while, not at once.
        assert!(ensign.take(&bigger, Err("refused".into()), start).is_err());
        assert!(ensign.due(start).is_empty());
        assert!(
            ensign
                .due(start + RETRY - Duration::from_secs(1))
                .is_empty()
        );
        assert_eq!(hall(&ensign, start + RETRY), bigger);
        // A new template: at once.
        ensign.chart(
            vec!["hall".into(), "foyer".into()],
            "https://qr.example/{url}",
        );
        assert_eq!(
            hall(&ensign, start).url,
            "https://qr.example/https%3A%2F%2Fharbour.example%2Fd%2Fhall"
        );
    }

    #[test]
    fn only_a_png_that_fits_is_taken_and_the_last_one_stays() {
        let ensign = charted(None);
        let now = Instant::now();
        let due = hall(&ensign, now);
        // Narrower than asked: taken.
        assert_eq!(
            ensign.take(&due, Ok(png(100, 100, [0, 0, 0])), now),
            Ok((100, 100))
        );
        let taken = ensign.join("hall").unwrap();
        assert_eq!((taken.image.width(), taken.image.height()), (100, 100));
        assert!(!taken.plain);
        assert!(!ensign.code("hall").unwrap().plain);
        assert_eq!(taken.url, "https://harbour.example/d/hall");
        for (wrong, why) in [
            (Ok(png(121, 100, [9, 9, 9])), "wide"),
            (Ok(png(120, 361, [9, 9, 9])), "larger than the display"),
            (Ok(b"<html>busy</html>".to_vec()), "no PNG"),
            (Ok(vec![0; MAX_PNG as usize + 1]), "larger than"),
            (Err("timed out".into()), "timed out"),
        ] {
            let failed = ensign.take(&due, wrong, now).unwrap_err();
            assert!(failed.contains(why), "{failed}");
            assert_eq!(ensign.join("hall").unwrap(), taken, "{why}");
        }
    }

    #[test]
    fn an_image_for_a_display_or_template_since_changed_is_left() {
        let ensign = charted(None);
        let now = Instant::now();
        let due = hall(&ensign, now);
        ensign.chart(vec!["hall".into()], "");
        assert!(
            ensign
                .take(&due, Ok(png(100, 100, [0, 0, 0])), now)
                .is_err()
        );
        assert_eq!(
            ensign.join("hall").unwrap().image,
            plain("https://harbour.example/d/hall").unwrap()
        );
        let ensign = charted(None);
        let due = hall(&ensign, now);
        ensign.sized("hall", (1920, 1080));
        assert!(
            ensign
                .take(&due, Ok(png(100, 100, [0, 0, 0])), now)
                .is_err()
        );
    }

    #[test]
    fn in_dev_mode_every_code_leads_to_the_dev_route() {
        let ensign = Ensign::new(HARBOUR, None);
        assert_eq!(ensign.url("hall"), "https://harbour.example/d/hall");
        ensign.route("https://harbour.example/dev/abc");
        for display in ["hall", "foyer"] {
            let code = ensign.code(display).unwrap();
            assert_eq!(code.url, "https://harbour.example/dev/abc");
            assert_eq!(code.display, display);
            let image = plain("https://harbour.example/dev/abc").unwrap();
            assert_eq!((code.width, code.height), (image.width(), image.height()));
            assert_eq!(code.rgba, image.to_rgba());
        }
        // A new route, a new code.
        ensign.route("https://harbour.example/dev/xyz");
        assert_eq!(
            ensign.code("hall").unwrap().url,
            "https://harbour.example/dev/xyz"
        );
    }

    #[test]
    fn the_turns_are_60_seconds_until_harbour_says_otherwise() {
        let ensign = Ensign::new(HARBOUR, None);
        assert_eq!(ensign.rotate(), Duration::from_secs(60));
        ensign.set_rotate(0);
        assert_eq!(ensign.rotate(), Duration::ZERO);
        ensign.set_rotate(3600);
        assert_eq!(ensign.rotate(), Duration::from_secs(3600));
    }

    #[test]
    fn without_an_image_the_code_is_a_plain_one() {
        let ensign = Ensign::new(HARBOUR, None);
        let join = ensign.join("hall").unwrap();
        assert_eq!(join.url, "https://harbour.example/d/hall");
        assert!(join.plain);
        assert!(ensign.code("hall").unwrap().plain);
        let code = QrCode::encode_text(&join.url, QrCodeEcc::Medium).unwrap();
        let side = u32::try_from(code.size()).unwrap() + 8;
        assert_eq!((join.image.width(), join.image.height()), (side, side));
        let white = Some(Color::from_rgb(255, 255, 255));
        // The quiet zone is light, the finder's corner dark, module for
        // pixel.
        for at in [(0, 0), (3, 3), (side - 1, side - 1), (3, side - 1)] {
            assert_eq!(join.image.get(at.0, at.1), white, "{at:?}");
        }
        for at in [(4, 4), (10, 4), (4, 10), (side - 5, 4), (4, side - 5)] {
            assert_eq!(join.image.get(at.0, at.1), Some(Color::BLACK), "{at:?}");
        }
        assert_eq!(join.image.get(5, 5), white);
        for x in 0..side {
            for y in 0..side {
                let module = code.get_module(x as i32 - 4, y as i32 - 4);
                let pixel = if module { Some(Color::BLACK) } else { white };
                assert_eq!(join.image.get(x, y), pixel, "({x}, {y})");
            }
        }
    }

    #[test]
    fn images_are_kept_across_a_restart_and_go_with_their_display() {
        let dir = scratch("kept");
        let ensign = charted(Some(dir.clone()));
        let now = Instant::now();
        let due = hall(&ensign, now);
        ensign
            .take(&due, Ok(png(100, 100, [0, 0, 0])), now)
            .unwrap();
        assert!(dir.join("hall.png").is_file());
        assert!(!dir.join("hall.png.part").exists());
        // Something else in the directory is left alone.
        fs::write(dir.join("notes.txt"), "mine").unwrap();
        fs::write(dir.join("Not A Name.png"), png(1, 1, [0, 0, 0])).unwrap();
        // Restarted, before harbour lists anything or the generator answers.
        let restarted = Ensign::new(HARBOUR, Some(dir.clone()));
        assert_eq!(restarted.join("hall").unwrap().image.width(), 100);
        // harbour lists hall no more: its image goes, here and on disk.
        restarted.chart(vec!["foyer".into()], TEMPLATE);
        assert_eq!(
            restarted.join("hall").unwrap().image,
            plain("https://harbour.example/d/hall").unwrap()
        );
        assert!(!dir.join("hall.png").exists());
        assert!(dir.join("notes.txt").is_file());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_survey_tells_the_ensign_the_displays_size() {
        use crate::bridge::Displays;
        let displays = Displays::new(vec![("hall".into(), "10.0.0.5:1337".into())], |_| {
            Ok(("10.0.0.5:1337".parse().unwrap(), (640, 360)))
        });
        let ensign = Arc::new(Ensign::new(HARBOUR, None));
        ensign.chart(vec!["hall".into()], TEMPLATE);
        displays.sizes_to(Arc::clone(&ensign));
        assert!(ensign.due(Instant::now()).is_empty());
        displays.station("hall").unwrap();
        assert_eq!(hall(&ensign, Instant::now()).size, (640, 360));
    }

    /// A generator on this host that answers each request with what `answer`
    /// makes of its path: a status and a body, or nothing at all. Its
    /// address, `http://HOST:PORT`.
    fn generator(answer: impl Fn(&str) -> Option<(u16, Vec<u8>)> + Send + 'static) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                reader.read_line(&mut first).unwrap();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                }
                let path = first.split(' ').nth(1).unwrap_or("").to_string();
                if let Some((status, body)) = answer(&path) {
                    let head = format!(
                        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(&body);
                }
            }
        });
        address
    }

    #[test]
    fn the_fetcher_takes_a_200_within_the_limit() {
        let image = png(120, 120, [0, 0, 0]);
        let served = image.clone();
        let base = generator(move |path| match path {
            "/ok" => Some((200, served.clone())),
            "/missing" => Some((404, b"no".to_vec())),
            "/huge" => Some((200, vec![0; MAX_PNG as usize + 1])),
            _ => None,
        });
        let fetch = fetcher();
        assert_eq!(fetch(&format!("{base}/ok")), Ok(image));
        assert!(
            fetch(&format!("{base}/missing"))
                .unwrap_err()
                .contains("404")
        );
        assert!(
            fetch(&format!("{base}/huge"))
                .unwrap_err()
                .contains("larger")
        );
        assert!(fetch(&format!("{base}/silent")).is_err());
    }

    #[test]
    fn a_change_while_fetching_is_not_missed() {
        let ensign = Arc::new(Ensign::new(HARBOUR, None));
        ensign.chart(vec!["hall".into(), "foyer".into()], TEMPLATE);
        ensign.sized("hall", (640, 360));
        let stop = Arc::new(AtomicBool::new(false));
        let running = {
            let (ensign, stop) = (Arc::clone(&ensign), Arc::clone(&stop));
            thread::spawn(move || {
                // Foyer's size comes while hall's image is fetched.
                let fetch = |url: &str| {
                    if url.contains("hall") {
                        ensign.sized("foyer", (320, 240));
                        Ok(png(120, 120, [0, 0, 0]))
                    } else {
                        Ok(png(80, 80, [0, 0, 0]))
                    }
                };
                ensign.run(&fetch, &stop);
            })
        };
        // Well before the thread looks again by itself.
        let deadline = Instant::now() + LOOK / 3;
        while ensign.join("foyer").unwrap().plain {
            assert!(Instant::now() < deadline, "foyer's size was missed");
            thread::sleep(Duration::from_millis(20));
        }
        stop.store(true, Ordering::Relaxed);
        running.join().unwrap();
    }

    #[test]
    fn the_thread_fetches_what_is_due_and_stops() {
        let base = generator(|path| {
            let width: u32 = path.rsplit('=').next()?.parse().ok()?;
            Some((200, png(width, width, [0, 0, 0])))
        });
        let ensign = Arc::new(Ensign::new(HARBOUR, None));
        let stop = Arc::new(AtomicBool::new(false));
        let running = {
            let (ensign, stop) = (Arc::clone(&ensign), Arc::clone(&stop));
            thread::spawn(move || ensign.run(&fetcher(), &stop))
        };
        // Told after it started: woken by the change.
        ensign.chart(
            vec!["hall".into()],
            &format!("{base}/render.png?width={{width}}"),
        );
        ensign.sized("hall", (640, 360));
        let deadline = Instant::now() + Duration::from_secs(10);
        while ensign.join("hall").unwrap().image.width() != 120 {
            assert!(Instant::now() < deadline, "never fetched");
            thread::sleep(Duration::from_millis(20));
        }
        stop.store(true, Ordering::Relaxed);
        running.join().unwrap();
    }
}
