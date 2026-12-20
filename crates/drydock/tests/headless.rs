//! The drydock binary in headless mode, driven the way an agent drives it:
//! draw over Pixelflut, take screenshots over the control connection.

// This whole file is test code, but `allow-unwrap-in-tests` only covers
// `#[test]` functions, not the helpers shared between them.
#![allow(clippy::unwrap_used)]

use std::io::{BufRead, BufReader, Cursor, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{fs, thread};

struct Drydock {
    child: Child,
    /// What drydock wrote to standard error so far.
    stderr: Arc<Mutex<String>>,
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
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stderr = Arc::new(Mutex::new(String::new()));
        {
            let (mut from, to) = (child.stderr.take().unwrap(), Arc::clone(&stderr));
            thread::spawn(move || {
                let mut buffer = [0; 4096];
                while let Ok(n @ 1..) = std::io::Read::read(&mut from, &mut buffer) {
                    to.lock()
                        .unwrap()
                        .push_str(&String::from_utf8_lossy(&buffer[..n]));
                }
            });
        }
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        // The rest is read and dropped: a closed pipe would make drydock's
        // next line on stdout fail, and drydock with it.
        thread::spawn(move || std::io::copy(&mut stdout, &mut std::io::sink()));
        let addr = |after: &str| -> SocketAddr {
            let rest = &line[line.find(after).unwrap() + after.len()..];
            rest.split([',', ' ']).next().unwrap().parse().unwrap()
        };
        Drydock {
            pixelflut: addr("Pixelflut on "),
            control: addr("control on "),
            child,
            stderr,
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
        self.control_lines(command, 1).remove(0)
    }

    /// Sends a command and reads answer lines up to and including `END`.
    fn control_until_end(&self, command: &str) -> Vec<String> {
        let mut lines = self.control_lines(command, usize::MAX);
        assert_eq!(lines.pop().as_deref(), Some("END\n"));
        lines
    }

    fn control_lines(&self, command: &str, max: usize) -> Vec<String> {
        let mut stream = TcpStream::connect(self.control).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        writeln!(stream, "{command}").unwrap();
        let mut reader = BufReader::new(stream);
        let mut lines = Vec::new();
        while lines.len() < max {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let end = line == "END\n";
            lines.push(line);
            if end {
                break;
            }
        }
        lines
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
        // The gradient is nowhere black: where red and green are low, blue
        // is high.
        if left.iter().all(|&i| pixels[i] != 0) {
            break;
        }
        assert!(Instant::now() < deadline, "fog never covered its area");
        thread::sleep(Duration::from_millis(50));
    }
}

/// The value of `key=value` in a statistics line.
fn field(line: &str, key: &str) -> u64 {
    let prefix = format!("{key}=");
    line.split_whitespace()
        .find_map(|f| f.strip_prefix(&prefix))
        .unwrap()
        .parse()
        .unwrap()
}

#[test]
fn stats_count_connections_pixels_and_fog() {
    let drydock = Drydock::start("stats", &["--fog", "0,0,2,2,100"]);
    // Kept open, so it shows as an open connection.
    let mut open = TcpStream::connect(drydock.pixelflut).unwrap();
    open.write_all(b"PX 1 1 ffffff\nPX 99 0 ffffff\nnonsense\n")
        .unwrap();
    drydock.draw("PX 0 0 ff0000\nPX 1 0 ff0000\n");
    // Statistics are sampled once per second; a sample may fall between
    // the lines of the open connection, or before the drawing one is seen
    // closed, so all of it is waited for, a busy machine making that later.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let lines = drydock.control_until_end("STATS");
        let total = &lines[0];
        assert!(total.starts_with("total "), "{total}");
        // Before the first sample, the report is empty and has no fog line.
        let fog = lines
            .iter()
            .find(|l| l.starts_with("fog "))
            .map_or(0, |l| field(l, "pixels"));
        let connections: Vec<_> = lines
            .iter()
            .filter(|l| l.starts_with("connection "))
            .collect();
        if field(total, "pixels") == 3
            && fog > 0
            && field(total, "outside") == 1
            && field(total, "invalid") == 1
            && field(total, "connections_open") == 1
            && field(total, "connections_total") == 2
            && connections.len() == 1
            && field(connections[0], "pixels") == 1
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "statistics never showed it: {lines:?}"
        );
        thread::sleep(Duration::from_millis(200));
    }
}

#[test]
fn drydock_answers_after_printing_more_than_its_first_line() {
    // Statistics every 50 ms: lines on stdout after the first, which the
    // tests read; drydock must not die of writing them.
    let drydock = Drydock::start("prints", &["--stats-interval", "0.05"]);
    thread::sleep(Duration::from_millis(300));
    let answer = drydock.control("SCREENSHOT");
    assert!(answer.starts_with("OK "), "{answer}");
    let stderr = drydock.stderr.lock().unwrap().clone();
    assert!(!stderr.contains("panicked"), "{stderr}");
}
