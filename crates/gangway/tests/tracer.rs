//! The tracer of plan 0005: a phone's press goes through harbour and
//! gangway to the captain, with the display the phone was opened at.

mod common;

use std::collections::BTreeMap;
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use captain::bridge::Call;
use captain::gangway::{Notice, Terms};
use common::{LOCAL, Phone};
use gangway::board::Board;
use gangway::dock::{self, Dock};
use gangway::phone::{ToPhone, VERSION};
use harbour::{Harbour, Limits, Settings, Timing};
use pixelgischt::controller::{
    Change, Control, Controller, Kind, Layout, MOTION, Orientation, Setting, Value,
};
use pixelgischt::game::Input;
use tiny_http::Server;
use ureq::Agent;

const TOKEN: &str = "0123456789abcdef";

#[test]
fn a_press_reaches_the_captain() {
    // harbour, on the internet.
    let server = Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.server_addr().to_ip().unwrap());
    let harbour = Harbour::single(
        Settings {
            forwarded: false,
            timing: Timing {
                answer: Duration::from_secs(10),
                dock: Duration::from_secs(1),
            },
            limits: Limits::default(),
        },
        TOKEN,
    );
    thread::spawn(move || harbour::serve(server, &harbour));

    // The captain's end of the gangway link, with two displays.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let captain_addr = listener.local_addr().unwrap().to_string();
    let (to_game, game) = mpsc::channel();
    let terms = Terms {
        displays: vec!["hall".to_string(), "foyer".to_string()],
        rate: 30,
    };
    // The game running has one button and a text, which it sets.
    let control = |name: &str, kind, area| Control {
        name: name.into(),
        kind,
        label: String::new(),
        colour: String::new(),
        area,
        range: [-1.0, 1.0],
        spring: false,
    };
    let controller = Controller {
        layouts: vec![Layout {
            name: "main".into(),
            orientation: Orientation::Portrait,
            fallback: None,
            controls: vec![
                control("turn", Kind::Button, [0.0, 0.0, 100.0, 80.0]),
                control("note", Kind::Text, [0.0, 80.0, 100.0, 20.0]),
            ],
        }],
    };
    let ahoy = Setting {
        value: Some(Value::Text("Ahoy".into())),
        ..Setting::default()
    };
    let notice = Arc::new(Notice::new());
    notice.post(controller.clone(), vec![]);
    notice.change(&[Change::Set {
        player: None,
        control: "note".into(),
        setting: ahoy.clone(),
    }]);
    {
        let notice = Arc::clone(&notice);
        thread::spawn(move || captain::gangway::listen(listener, terms, notice, to_game));
    }

    // gangway, next to the captain.
    let stop = Arc::new(AtomicBool::new(false));
    let board = Arc::new(Board::new());
    let (send, hails) = mpsc::channel();
    {
        let (board, stop) = (Arc::clone(&board), Arc::clone(&stop));
        thread::spawn(move || gangway::captain::run(&captain_addr, &hails, &board, &stop));
    }
    {
        let (base, board, stop) = (base.clone(), Arc::clone(&board), Arc::clone(&stop));
        thread::spawn(move || {
            let dock = Dock::new(&base, TOKEN);
            dock::run(&dock, LOCAL, &board, &send, &stop);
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
    assert_eq!(
        phone.hello(VERSION, "0123456789abcdef"),
        ToPhone::Welcome { player: 1 }
    );
    // The controller of the game, from the captain, and what it set.
    assert_eq!(
        phone.next(),
        ToPhone::Game {
            controller,
            pictures: vec![]
        }
    );
    assert_eq!(phone.next(), ToPhone::Layout(Some("main".into())));
    assert_eq!(
        phone.next(),
        ToPhone::Set(BTreeMap::from([("note".to_string(), ahoy)]))
    );
    assert_eq!(
        game.recv_timeout(Duration::from_secs(5)),
        Ok(Call::Aboard {
            player: 1,
            display: "foyer".into(),
            name: "Player 1".into(),
        })
    );
    // Whether the phone has a motion sensor: it has none.
    let motion = Call::Input(Input {
        player: 1,
        control: MOTION.into(),
        value: 0.0,
    });
    assert_eq!(game.recv_timeout(Duration::from_secs(5)), Ok(motion));

    // A change the game makes reaches the phone.
    notice.change(&[Change::Set {
        player: Some(1),
        control: "note".into(),
        setting: Setting {
            shown: Some(false),
            ..Setting::default()
        },
    }]);
    let ToPhone::Set(set) = phone.next() else {
        panic!("not a set");
    };
    assert_eq!(set["note"].shown, Some(false));

    // A press; the phone keeps sending its state, as the page does.
    let mut got = None;
    for _ in 0..250 {
        phone.state(r#"{"turn":[1,true]}"#);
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
        phone.state(r#"{"turn":[1,true]}"#);
    }
    assert!(game.recv_timeout(Duration::from_millis(300)).is_err());
}
