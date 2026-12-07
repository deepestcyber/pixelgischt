//! The tracer of plan 0005: a phone's press goes through harbour and
//! gangway to the captain.

mod common;

use std::collections::BTreeMap;
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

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
        displays: BTreeMap::from([("test".to_string(), TOKEN.to_string())]),
        forwarded: false,
        timing: Timing {
            answer: Duration::from_secs(10),
            dock: Duration::from_secs(1),
        },
        limits: Limits::default(),
    });
    thread::spawn(move || harbour::serve(server, &harbour));

    // The captain's end of the gangway link.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let captain_addr = listener.local_addr().unwrap().to_string();
    let (to_game, game) = mpsc::channel();
    thread::spawn(move || captain::gangway::listen(listener, to_game));

    // gangway, next to the captain.
    let stop = Arc::new(AtomicBool::new(false));
    let (send, input) = mpsc::channel();
    {
        let stop = Arc::clone(&stop);
        thread::spawn(move || gangway::captain::run(&captain_addr, &input, &stop));
    }
    {
        let (base, stop) = (base.clone(), Arc::clone(&stop));
        thread::spawn(move || {
            let dock = Dock::new(&base, "test", TOKEN);
            dock::run(&dock, LOCAL, &send, &stop);
        });
    }

    // The phone posts its offer to harbour and gets gangway's answer.
    let (mut phone, offer) = Phone::new();
    let agent: Agent = Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .build()
        .into();
    let body = serde_json::json!({ "sdp": offer }).to_string();
    let answer: serde_json::Value = serde_json::from_str(
        &agent
            .post(&format!("{base}/api/offer/test"))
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
        Some(Input {
            player: 1,
            control: "turn".into(),
            value: 1.0
        })
    );
    // Only one press, however often the state comes.
    for _ in 0..10 {
        phone.state(r#"{"turn":1}"#);
    }
    assert!(game.recv_timeout(Duration::from_millis(300)).is_err());
}
