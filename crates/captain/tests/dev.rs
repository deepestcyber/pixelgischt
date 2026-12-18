//! The captain in dev mode (ADR 42): it opens a dev route on harbour and
//! says where the phones play, before any display answers.

use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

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

/// Kills the captain however the test ends.
struct Kill(std::process::Child);

impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn the_captain_in_dev_mode_opens_a_route_and_says_where_phones_play() {
    let (base, harbour) = serve();
    harbour.allow_dev_routes(true).expect("allowed");
    let games = concat!(env!("CARGO_MANIFEST_DIR"), "/../../games");
    let key = std::env::temp_dir().join(format!("captain-dev-{}.key", std::process::id()));
    let mut captain = Kill(
        Command::new(env!("CARGO_BIN_EXE_captain"))
            .args(["--dev", &base])
            .args(["--display", "nowhere=127.0.0.1:1"])
            .args(["--listen", "127.0.0.1:0", "--input", "127.0.0.1:0"])
            .args(["--announce-phones", "192.168.1.5"])
            .args(["--game", &format!("{games}/pirates")])
            .args(["--figurehead", &format!("{games}/tracer")])
            .arg("--key")
            .arg(&key)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("the captain starts"),
    );
    let stdout = captain.0.stdout.take().expect("its output");
    let (lines, said) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if lines.send(line).is_err() {
                break;
            }
        }
    });
    let page = loop {
        let line = said
            .recv_timeout(Duration::from_secs(20))
            .expect("the captain says where phones play");
        if let Some(page) = line.strip_prefix("captain: phones play at ") {
            break page.to_string();
        }
    };
    assert!(page.starts_with(&format!("{base}/dev/")), "{page}");
    assert_eq!(harbour.dev_routes(), (true, 1));
    let _ = std::fs::remove_file(&key);
}
