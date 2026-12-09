//! The tracer of plan 0005: a phone's press goes through harbour and
//! gangway to the captain's deck, with the display the phone was opened at.

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use common::{LOCAL, Phone, TestKey};
use gangway::board::Board;
use gangway::dock::{self, Dock};
use gangway::phone::{ToPhone, VERSION};
use gangway::{Deck, Hail};
use harbour::{Harbour, Limits, Settings, Timing};
use pixelgischt::controller::{
    Change, Control, Controller, Kind, Layout, MOTION, Orientation, Setting, Value,
};
use pixelgischt::game::Input;
use tiny_http::Server;
use ureq::Agent;

#[test]
fn a_press_reaches_the_captain() {
    // harbour, on the internet, which knows the captain's key.
    let key = TestKey::new();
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
        &gangway::dock::Signer::public_key(&*key),
    );
    thread::spawn(move || harbour::serve(server, &harbour));

    // What the captain posts for gangway: two displays, its tick rate.
    let board = Arc::new(Board::new());
    board.welcome(vec!["hall".to_string(), "foyer".to_string()], 30);
    let (to_game, game) = mpsc::channel();
    let deck: Deck = Arc::new(move |hail| to_game.send(hail).is_ok());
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
    let rig = |changes: &[Change]| {
        let mut rig = pixelgischt::controller::Rig::default();
        for change in changes {
            rig.apply(change);
        }
        rig
    };
    let note = Change::Set {
        player: None,
        control: "note".into(),
        setting: ahoy.clone(),
    };
    board.post(controller.clone(), vec![]);
    board.rig(rig(std::slice::from_ref(&note)));

    // gangway, in the captain.
    let stop = Arc::new(AtomicBool::new(false));
    {
        let (base, board, stop) = (base.clone(), Arc::clone(&board), Arc::clone(&stop));
        thread::spawn(move || {
            let dock = Dock::new(&base, key).unwrap();
            dock::run(&dock, LOCAL, &board, &deck, &stop);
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
        Ok(Hail::Aboard {
            player: 1,
            display: "foyer".into(),
            name: "Player 1".into(),
        })
    );
    // Whether the phone has a motion sensor: it has none.
    let motion = Hail::Input(Input {
        player: 1,
        control: MOTION.into(),
        value: 0.0,
    });
    assert_eq!(game.recv_timeout(Duration::from_secs(5)), Ok(motion));

    // A change the game makes reaches the phone.
    board.rig(rig(&[
        note,
        Change::Set {
            player: Some(1),
            control: "note".into(),
            setting: Setting {
                shown: Some(false),
                ..Setting::default()
            },
        },
    ]));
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
        Some(Hail::Input(Input {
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
