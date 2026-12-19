//! A whole run (ADR 42): shipyard starts drydock, the captain in dev mode
//! and the sailors from the workspace's binaries, the captain opens a dev
//! route on a test harbour, shipyard prints its page with a QR code, and
//! Ctrl+C stops them all; on Windows, where a test cannot send Ctrl+C, a
//! killed shipyard takes them all with it. Needs the workspace built, as
//! `cargo test` does.

use std::io::{BufRead, BufReader};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use harbour::{Harbour, Limits, Settings, Timing};

fn serve() -> (String, Arc<Harbour>) {
    let server = TcpListener::bind("127.0.0.1:0").expect("a free port");
    let base = format!("http://{}", server.local_addr().expect("an address"));
    let harbour = Harbour::single(
        Settings {
            forwarded: false,
            timing: Timing::default(),
            limits: Limits::default(),
            github: harbour::GITHUB.into(),
        },
        &[7; 32],
    );
    {
        let harbour = Arc::clone(&harbour);
        thread::spawn(move || harbour::serve(server, &harbour));
    }
    (base, harbour)
}

/// The first of five free ports in a row.
fn free_ports() -> u16 {
    for _ in 0..100 {
        let base = TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .expect("a free port")
            .port();
        if base > 65530 {
            continue;
        }
        if (base..base + 5).all(|p| TcpListener::bind(("127.0.0.1", p)).is_ok()) {
            return base;
        }
    }
    panic!("no five free ports in a row");
}

/// Where the workspace's binaries are: beside shipyard's.
fn binaries() -> PathBuf {
    let dir = Path::new(env!("CARGO_BIN_EXE_shipyard"))
        .parent()
        .expect("a directory")
        .to_path_buf();
    for name in ["drydock", "captain", "helm", "sailor"] {
        let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
        assert!(
            dir.join(&name).exists(),
            "no {name} in {}: build the workspace first, as `cargo test` does",
            dir.display()
        );
    }
    dir
}

/// Stops shipyard however the test ends: Ctrl+C first on Unix, so that it
/// stops its children too, which a kill would leave running there.
struct Kill(std::process::Child);

impl Drop for Kill {
    fn drop(&mut self) {
        #[cfg(unix)]
        let _ = interrupt(self.0.id());
        let until = Instant::now() + Duration::from_secs(10);
        while Instant::now() < until {
            if let Ok(Some(_)) = self.0.try_wait() {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Ctrl+C to process `pid`.
#[cfg(unix)]
fn interrupt(pid: u32) -> std::io::Result<bool> {
    Command::new("kill")
        .args(["-INT", &pid.to_string()])
        .status()
        .map(|s| s.success())
}

#[test]
fn shipyard_starts_all_prints_the_page_and_stops_all() {
    let bin = binaries();
    let (base, harbour) = serve();
    harbour.allow_dev_routes(true).expect("allowed");
    let port = free_ports();
    let games = concat!(env!("CARGO_MANIFEST_DIR"), "/../../games");
    let key_home = std::env::temp_dir().join(format!("shipyard-run-{}", std::process::id()));
    let mut shipyard = Kill(
        Command::new(env!("CARGO_BIN_EXE_shipyard"))
            .arg(format!("{games}/tracer"))
            .args([
                "--harbour",
                &base,
                "--headless",
                "--width",
                "320",
                "--height",
                "240",
            ])
            .args(["--announce-phones", "192.168.1.5", "--sailors", "1"])
            .args(["--port", &port.to_string()])
            .arg("--bin")
            .arg(&bin)
            // The captain's key goes to its state directory.
            .env("XDG_STATE_HOME", &key_home)
            .env("LOCALAPPDATA", &key_home)
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("shipyard starts"),
    );
    let stdout = shipyard.0.stdout.take().expect("its output");
    let (lines, said) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if lines.send(line).is_err() {
                break;
            }
        }
    });
    let mut seen = Vec::new();
    let mut wait_for = |what: &dyn Fn(&str) -> bool| -> String {
        let until = Instant::now() + Duration::from_secs(60);
        loop {
            let line = said
                .recv_timeout(until.saturating_duration_since(Instant::now()))
                .unwrap_or_else(|_| panic!("not said; said so far:\n{}", seen.join("\n")));
            seen.push(line.clone());
            if what(&line) {
                return line;
            }
        }
    };
    let page = wait_for(&|l| l.starts_with("shipyard: phones play at "));
    let page = page
        .trim_start_matches("shipyard: phones play at ")
        .to_string();
    assert!(page.starts_with(&format!("{base}/dev/")), "{page}");
    assert_eq!(harbour.dev_routes(), (true, 1));
    // The QR code follows, and the sailor comes aboard.
    wait_for(&|l| l.contains('█'));
    wait_for(&|l| l.starts_with(" sailor-1 | sailor: following captain"));
    let display = SocketAddr::from(([127, 0, 0, 1], port));
    #[cfg(unix)]
    {
        // Ctrl+C: all stop.
        assert!(interrupt(shipyard.0.id()).expect("kill runs"));
        let status = shipyard.0.wait().expect("shipyard ends");
        assert!(status.success(), "{status}");
    }
    #[cfg(not(unix))]
    {
        // Killed, shipyard takes its children with it.
        shipyard.0.kill().expect("shipyard is killed");
        shipyard.0.wait().expect("shipyard ends");
        let until = Instant::now() + Duration::from_secs(10);
        while Instant::now() < until
            && TcpStream::connect_timeout(&display, Duration::from_millis(500)).is_ok()
        {
            thread::sleep(Duration::from_millis(100));
        }
    }
    assert!(TcpStream::connect_timeout(&display, Duration::from_millis(500)).is_err());
    let _ = std::fs::remove_dir_all(&key_home);
}
