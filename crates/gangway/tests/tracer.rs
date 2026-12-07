//! The tracer of plan 0005: a phone's press goes through harbour and
//! gangway to the captain, with the display the phone was opened at.

mod common;

use std::net::TcpListener;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use captain::bridge::Call;
use common::{LOCAL, Phone};
use gangway::dock::{self, Dock};
use gangway::phone::{ToPhone, VERSION};
use harbour::{Harbour, Limits, Settings, Timing};
use pixelgischt::game::Input;
use tiny_http::Server;
use ureq::Agent;

const TOKEN: &str = "0123456789abcdef";

#[test]
fn a_press_reaches_the_captain() {
    // harbour, on the internet.
    let server = Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.server_addr().to_ip().unwrap());
    let harbour = Harbour::new(Settings {
        token: TOKEN.to_string(),
        forwarded: false,
        timing: Timing {
            answer: Duration::from_secs(10),
            dock: Duration::from_secs(1),
        },
        limits: Limits::default(),
    });
    thread::spawn(move || harbour::serve(server, &harbour));

    // The captain's end of the gangway link, with two displays.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let captain_addr = listener.local_addr().unwrap().to_string();
    let (to_game, game) = mpsc::channel();
    let names = vec!["hall".to_string(), "foyer".to_string()];
    thread::spawn(move || captain::gangway::listen(listener, names, to_game));

    // gangway, next to the captain.
    let stop = Arc::new(AtomicBool::new(false));
    let displays = Arc::new(Mutex::new(Vec::new()));
    let (send, hails) = mpsc::channel();
    {
        let (displays, stop) = (Arc::clone(&displays), Arc::clone(&stop));
        thread::spawn(move || gangway::captain::run(&captain_addr, &hails, &displays, &stop));
    }
    {
        let (base, displays, stop) = (base.clone(), Arc::clone(&displays), Arc::clone(&stop));
        thread::spawn(move || {
            let dock = Dock::new(&base, TOKEN);
            dock::run(&dock, LOCAL, &displays, &send, &stop);
        });
    }

    // harbour learns the displays from gangway, which learnt them from the
    // captain.
    let agent: Agent = Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .http_status_as_error(false)
        .build()
        .into();
    let index = || {
        let mut response = agent.get(&format!("{base}/")).call().unwrap();
        response.body_mut().read_to_string().unwrap()
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while !index().contains("/d/foyer") {
        assert!(
            Instant::now() < deadline,
            "harbour never learnt the displays"
        );
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        agent
            .get(&format!("{base}/d/cellar"))
            .call()
            .unwrap()
            .status(),
        404
    );

    // The phone posts its offer for the foyer to harbour and gets gangway's
    // answer.
    let (mut phone, offer) = Phone::new();
    let body = serde_json::json!({ "sdp": offer }).to_string();
    let answer: serde_json::Value = serde_json::from_str(
        &agent
            .post(&format!("{base}/api/offer/foyer"))
            .send(&body)
            .unwrap()
            .body_mut()
            .read_to_string()
            .unwrap(),
    )
    .unwrap();
    phone.accept(answer["sdp"].as_str().unwrap());
    phone.open();
    assert_eq!(phone.hello(VERSION), ToPhone::Welcome { player: 1 });
    assert_eq!(
        game.recv_timeout(Duration::from_secs(5)),
        Ok(Call::Aboard {
            player: 1,
            display: "foyer".into()
        })
    );

    // A press; the phone keeps sending its state, as the page does.
    let mut got = None;
    for _ in 0..250 {
        phone.state(r#"{"turn":1}"#);
        if let Ok(event) = game.recv_timeout(Duration::from_millis(20)) {
            got = Some(event);
            break;
        }
    }
    assert_eq!(
        got,
        Some(Call::Input(Input {
            player: 1,
            control: "turn".into(),
            value: 1.0
        }))
    );
    // Only one press, however often the state comes.
    for _ in 0..10 {
        phone.state(r#"{"turn":1}"#);
    }
    assert!(game.recv_timeout(Duration::from_millis(300)).is_err());
}
