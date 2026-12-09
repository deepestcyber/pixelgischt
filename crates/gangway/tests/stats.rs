//! The sailors' statistics (ADR 21) go from the captain through gangway to
//! harbour, which shows them to everyone.

use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use captain::gangway::{Notice, Terms};
use gangway::board::Board;
use gangway::dock::{self, Dock};
use harbour::{Harbour, Limits, Settings, Timing};
use pixelgischt::stats::{Stats, Total};
use tiny_http::Server;
use ureq::Agent;

const TOKEN: &str = "0123456789abcdef";

fn stats(pixels: u64) -> Stats {
    Stats {
        display: "hall".into(),
        game: Some("Pixel Pirates".into()),
        sailors: vec![],
        totals: vec![Total {
            name: "anna".into(),
            pixels,
            bytes: pixels * 20,
            first: 1,
            last: 2,
        }],
    }
}

#[test]
fn the_statistics_reach_harbours_page() {
    let server = Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.server_addr().to_ip().unwrap());
    let harbour = Harbour::single(
        Settings {
            forwarded: false,
            timing: Timing::default(),
            limits: Limits::default(),
        },
        TOKEN,
    );
    thread::spawn(move || harbour::serve(server, &harbour));

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let captain_addr = listener.local_addr().unwrap().to_string();
    let (to_game, _game) = mpsc::channel();
    let terms = Terms {
        displays: vec!["hall".to_string()],
        rate: 30,
    };
    let notice = Arc::new(Notice::new());
    {
        let notice = Arc::clone(&notice);
        thread::spawn(move || captain::gangway::listen(listener, terms, notice, to_game));
    }

    let stop = Arc::new(AtomicBool::new(false));
    let board = Arc::new(Board::new());
    let (_send, hails) = mpsc::channel();
    {
        let (board, stop) = (Arc::clone(&board), Arc::clone(&stop));
        thread::spawn(move || gangway::captain::run(&captain_addr, &hails, &board, &stop));
    }
    {
        let (base, board, stop) = (base.clone(), Arc::clone(&board), Arc::clone(&stop));
        thread::spawn(move || {
            let dock = Dock::new(&base, TOKEN);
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
    notice.stats(stats(1000));
    wait_for(1000);
    notice.stats(stats(2500));
    wait_for(2500);
    let mut response = agent.get(&format!("{base}/stats")).call().unwrap();
    let page = response.body_mut().read_to_string().unwrap();
    assert!(page.contains("Pixel Pirates") && page.contains("<td>anna</td>"));
    stop.store(true, Ordering::Relaxed);
}

#[test]
fn an_older_harbour_takes_no_statistics() {
    // A harbour that knows no `/api/stats`, and one that fails.
    let serve = |status: u16| {
        let server = Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.server_addr().to_ip().unwrap());
        thread::spawn(move || {
            for request in server.incoming_requests() {
                let _ = request.respond(tiny_http::Response::empty(status));
            }
        });
        base
    };
    let old = Dock::new(&serve(404), TOKEN);
    assert!(!old.stats(&stats(1)).unwrap());
    let broken = Dock::new(&serve(500), TOKEN);
    assert!(matches!(
        broken.stats(&stats(1)),
        Err(dock::DockError::Status(500))
    ));
}
