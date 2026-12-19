//! The sailors' statistics (ADR 21) go from the captain's board through
//! gangway to harbour, which shows them to everyone.

mod common;

use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use common::TestKey;
use gangway::board::Board;
use gangway::dock::{self, Dock, Signer};
use harbour::{Harbour, Limits, Settings, Timing};
use pixelgischt::stats::{Stats, Total};
use tiny_http::Server;
use ureq::Agent;

fn stats(pixels: u64) -> Stats {
    Stats {
        sailing: "0123456789abcdef".into(),
        version: "0.1.0".into(),
        display: "hall".into(),
        game: Some("Pixel Pirates".into()),
        source: None,
        sailors: vec![],
        totals: vec![Total {
            display: "hall".into(),
            name: "anna".into(),
            gang: String::new(),
            pixels,
            bytes: pixels * 20,
            sessions: 1,
            first: 1,
            last: 2,
        }],
        numbers: pixelgischt::stats::Numbers::default(),
        refused: vec![],
        voyages: vec![],
        soundings: vec![],
    }
}

#[test]
fn the_statistics_reach_harbours_page() {
    let key = TestKey::new();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.local_addr().unwrap());
    let harbour = Harbour::single(
        Settings {
            forwarded: false,
            timing: Timing::default(),
            limits: Limits::default(),
            github: harbour::GITHUB.into(),
        },
        &key.public_key(),
    );
    thread::spawn(move || harbour::serve(server, &harbour));

    let stop = Arc::new(AtomicBool::new(false));
    let board = Arc::new(Board::new());
    {
        let (base, board, stop) = (base.clone(), Arc::clone(&board), Arc::clone(&stop));
        thread::spawn(move || {
            let dock = Dock::new(&base, key).unwrap();
            dock::report(&dock, &board, Duration::from_millis(50), &stop);
        });
    }

    let agent: Agent = Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        .http_status_as_error(false)
        .build()
        .into();
    let shown = || -> serde_json::Value {
        let mut response = agent.get(&format!("{base}/api/stats")).call().unwrap();
        serde_json::from_str(&response.body_mut().read_to_string().unwrap()).unwrap()
    };
    let wait_for = |pixels: u64| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while shown()["totals"][0]["pixels"] != pixels {
            assert!(Instant::now() < deadline, "harbour never got {pixels}");
            thread::sleep(Duration::from_millis(20));
        }
    };
    board.stats(stats(1000));
    wait_for(1000);
    board.stats(stats(2500));
    wait_for(2500);
    let mut response = agent.get(&format!("{base}/stats")).call().unwrap();
    let page = response.body_mut().read_to_string().unwrap();
    assert!(page.contains("Pixel Pirates") && page.contains("<header>anna</header>"));
    stop.store(true, Ordering::Relaxed);
}

#[test]
fn an_older_harbour_takes_no_statistics() {
    // A harbour that logs the captain in but knows no `/api/stats`, and
    // one that fails.
    let serve = |status: u16| {
        let server = Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.server_addr().to_ip().unwrap());
        thread::spawn(move || {
            for request in server.incoming_requests() {
                let response = match request.url() {
                    "/api/challenge" => tiny_http::Response::from_string(r#"{"challenge":"00"}"#),
                    "/api/login" => tiny_http::Response::from_string(r#"{"session":"s"}"#),
                    _ => tiny_http::Response::from_string("").with_status_code(status),
                };
                let _ = request.respond(response);
            }
        });
        base
    };
    let old = Dock::new(&serve(404), TestKey::new()).unwrap();
    assert!(!old.stats(&stats(1)).unwrap());
    assert!(!old.telemetry(&Default::default()).unwrap());
    let broken = Dock::new(&serve(500), TestKey::new()).unwrap();
    assert!(matches!(
        broken.stats(&stats(1)),
        Err(dock::DockError::Status(500))
    ));
}

#[test]
fn the_captains_telemetry_goes_to_harbour_each_time_it_came() {
    use pixelgischt::telemetry::{LoopSample, Telemetry};
    use std::sync::Mutex;
    use std::sync::mpsc;
    // A harbour that logs the captain in and passes on what is posted to
    // `/api/telemetry`.
    let server = Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.server_addr().to_ip().unwrap());
    let (posted, bodies) = mpsc::channel();
    let posted = Mutex::new(posted);
    thread::spawn(move || {
        for mut request in server.incoming_requests() {
            let response = match request.url() {
                "/api/challenge" => tiny_http::Response::from_string(r#"{"challenge":"00"}"#),
                "/api/login" => tiny_http::Response::from_string(r#"{"session":"s"}"#),
                "/api/telemetry" => {
                    let mut body = String::new();
                    request.as_reader().read_to_string(&mut body).unwrap();
                    let _ = posted.lock().unwrap().send(body);
                    tiny_http::Response::from_string("{}")
                }
                _ => tiny_http::Response::from_string("{}").with_status_code(404),
            };
            let _ = request.respond(response);
        }
    });
    let stop = Arc::new(AtomicBool::new(false));
    let board = Arc::new(Board::new());
    {
        let (board, stop) = (Arc::clone(&board), Arc::clone(&stop));
        thread::spawn(move || {
            let dock = Dock::new(&base, TestKey::new()).unwrap();
            dock::report(&dock, &board, Duration::from_millis(20), &stop);
        });
    }
    let telemetry = |ticks| Telemetry {
        game_loop: Some(LoopSample {
            ticks,
            ..LoopSample::default()
        }),
        ..Telemetry::default()
    };
    let next = || {
        let body = bodies.recv_timeout(Duration::from_secs(10)).unwrap();
        serde_json::from_str::<Telemetry>(&body).unwrap()
    };
    board.telemetry(telemetry(30));
    assert_eq!(next(), telemetry(30));
    board.telemetry(telemetry(29));
    assert_eq!(next(), telemetry(29));
    // Once each: nothing new, nothing posted.
    assert!(bodies.recv_timeout(Duration::from_millis(200)).is_err());
    stop.store(true, Ordering::Relaxed);
}
