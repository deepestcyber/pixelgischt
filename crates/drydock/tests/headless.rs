//! The drydock binary in headless mode, driven the way an agent drives it:
//! draw over Pixelflut, take screenshots over the control connection.

// This whole file is test code, but `allow-unwrap-in-tests` only covers
// `#[test]` functions, not the helpers shared between them.
#![allow(clippy::unwrap_used)]

use std::io::{BufRead, BufReader, Cursor, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use std::{fs, thread};

struct Drydock {
    child: Child,
    pixelflut: SocketAddr,
    control: SocketAddr,
    dir: PathBuf,
}

impl Drydock {
    fn start(test: &str, extra: &[&str]) -> Drydock {
        let dir = std::env::temp_dir().join(format!(
            "drydock-headless-test-{}-{test}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let mut child = Command::new(env!("CARGO_BIN_EXE_drydock"))
            .args(["--headless", "--width", "8", "--height", "4"])
            .args(["--listen", "127.0.0.1:0", "--control", "127.0.0.1:0"])
            .arg("--screenshot-dir")
            .arg(&dir)
            .args(extra)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let addr = |after: &str| -> SocketAddr {
            let rest = &line[line.find(after).unwrap() + after.len()..];
            rest.split([',', ' ']).next().unwrap().parse().unwrap()
        };
        Drydock {
            pixelflut: addr("Pixelflut on "),
            control: addr("control on "),
            child,
            dir: fs::canonicalize(&dir).unwrap(),
        }
    }

    /// Sends lines and waits until they are applied (SIZE is answered after).
    fn draw(&self, lines: &str) {
        let mut stream = TcpStream::connect(self.pixelflut).unwrap();
        stream.write_all(lines.as_bytes()).unwrap();
        stream.write_all(b"SIZE\n").unwrap();
        let mut answer = String::new();
        BufReader::new(stream).read_line(&mut answer).unwrap();
        assert_eq!(answer, "SIZE 8 4\n");
    }

    fn control(&self, command: &str) -> String {
        let mut stream = TcpStream::connect(self.control).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        writeln!(stream, "{command}").unwrap();
        let mut answer = String::new();
        BufReader::new(stream).read_line(&mut answer).unwrap();
        answer
    }
}

impl Drop for Drydock {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// Decodes a PNG file into `0x00RRGGBB` pixels.
fn pixels(path: &Path) -> Vec<u32> {
    let bytes = fs::read(path).unwrap();
    let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!((info.width, info.height), (8, 4));
    buf[..info.buffer_size()]
        .as_chunks::<3>()
        .0
        .iter()
        .map(|&[r, g, b]| u32::from_be_bytes([0, r, g, b]))
        .collect()
}

#[test]
fn screenshot_on_demand_shows_what_was_drawn() {
    let drydock = Drydock::start("demand", &[]);
    drydock.draw("PX 0 0 ff0000\nPX 7 3 00ff00\n");
    let answer = drydock.control("SCREENSHOT");
    let path = PathBuf::from(answer.strip_prefix("OK ").unwrap().trim_end());
    assert!(path.starts_with(&drydock.dir), "{path:?}");
    let pixels = pixels(&path);
    assert_eq!(pixels[0], 0xff0000);
    assert_eq!(pixels[8 * 4 - 1], 0x00ff00);
    assert!(pixels[1..8 * 4 - 1].iter().all(|&p| p == 0));
}

#[test]
fn interval_screenshots_keep_latest_png_current() {
    let drydock = Drydock::start("interval", &["--screenshot-interval", "0.05"]);
    let latest = drydock.dir.join("latest.png");
    drydock.draw("PX 3 2 0000ff\n");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        // The file is renamed into place, so it is either absent or complete.
        if latest.exists() && pixels(&latest)[2 * 8 + 3] == 0x0000ff {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "latest.png never showed the pixel"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn fog_draws_only_in_its_area() {
    // The left half, 4x4 pixels, overwritten 50 times a second on average.
    let drydock = Drydock::start("fog", &["--fog", "0,0,4,4,50", "--seed", "1"]);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let answer = drydock.control("SCREENSHOT");
        let pixels = pixels(Path::new(answer.strip_prefix("OK ").unwrap().trim_end()));
        let (left, right): (Vec<_>, Vec<_>) = (0..32).partition(|i| i % 8 < 4);
        assert!(
            right.iter().all(|&i| pixels[i] == 0),
            "fog outside its area"
        );
        // Random colours: a fogged pixel is black only by a 1 in 2^24 chance.
        if left.iter().all(|&i| pixels[i] != 0) {
            break;
        }
        assert!(Instant::now() < deadline, "fog never covered its area");
        thread::sleep(Duration::from_millis(50));
    }
}
