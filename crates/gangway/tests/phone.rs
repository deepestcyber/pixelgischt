//! A phone connects to gangway over WebRTC, is greeted by its seat, gets
//! the game's controller, and its controls become input once per tick.

// `allow-unwrap-in-tests` covers `#[test]` functions only, not the helper.
#![allow(clippy::unwrap_used)]

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use common::{LOCAL, Phone};
use gangway::board::{Board, Seats};
use gangway::link::Link;
use gangway::phone::{self, ToPhone, VERSION};
use pixelgischt::controller::{Control, Controller, Kind, Orientation};
use pixelgischt::game::Input;
use pixelgischt::gangway::Hail;

const SEAT: &str = "seat0123456789ab";

/// A controller with one button, `turn`.
fn turn() -> Controller {
    Controller {
        orientation: Orientation::Portrait,
        controls: vec![Control {
            name: "turn".into(),
            kind: Kind::Button,
            label: "Turn".into(),
            colour: String::new(),
            area: [0.0, 0.0, 100.0, 100.0],
            range: [-1.0, 1.0],
        }],
    }
}

/// What the phones of one gangway share.
struct Gangway {
    board: Arc<Board>,
    seats: Arc<Seats>,
    hails: mpsc::Sender<Hail>,
    stop: Arc<AtomicBool>,
}

impl Gangway {
    /// A gangway whose captain posted the `turn` controller, and the input
    /// it passes on.
    fn new() -> (Gangway, mpsc::Receiver<Hail>) {
        let board = Arc::new(Board::new());
        board.welcome(vec!["hall".into()], 50);
        board.post(turn());
        let (hails, input) = mpsc::channel();
        let gangway = Gangway {
            board,
            seats: Arc::new(Seats::new()),
            hails,
            stop: Arc::new(AtomicBool::new(false)),
        };
        (gangway, input)
    }

    /// A phone connected to this gangway at the hall, and the thread that
    /// serves it.
    fn connect(&self) -> (Phone, thread::JoinHandle<()>) {
        let (mut phone, offer) = Phone::new();
        let (link, answer) = Link::answer(LOCAL, &offer).unwrap();
        let served = {
            let (board, seats, hails, stop) = (
                Arc::clone(&self.board),
                Arc::clone(&self.seats),
                self.hails.clone(),
                Arc::clone(&self.stop),
            );
            thread::spawn(move || {
                phone::serve(link, "hall", &board, &seats, &hails, &stop).unwrap()
            })
        };
        phone.accept(&answer);
        phone.open();
        (phone, served)
    }

    fn stop(&self, served: thread::JoinHandle<()>) {
        self.stop.store(true, Ordering::Relaxed);
        served.join().unwrap();
    }
}

/// The next input, while the phone keeps its link going.
fn next(phone: &mut Phone, input: &mpsc::Receiver<Hail>) -> Hail {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(hail) = input.try_recv() {
            return hail;
        }
        assert!(Instant::now() < deadline, "no input came");
        phone.link.poll(Duration::from_millis(10)).unwrap();
    }
}

/// Nothing comes for a while.
fn quiet(phone: &mut Phone, input: &mpsc::Receiver<Hail>) {
    for _ in 0..20 {
        phone.link.poll(Duration::from_millis(10)).unwrap();
    }
    assert!(input.try_recv().is_err());
}

fn turned(player: u32, value: f32) -> Hail {
    Hail::Input(Input {
        player,
        control: "turn".into(),
        value,
    })
}

#[test]
fn the_player_comes_aboard_and_presses_become_input() {
    let (gangway, input) = Gangway::new();
    let (mut phone, served) = gangway.connect();
    assert_eq!(phone.hello(VERSION, SEAT), ToPhone::Welcome { player: 1 });
    assert_eq!(phone.next(), ToPhone::Controller(turn()));
    assert_eq!(
        next(&mut phone, &input),
        Hail::Aboard {
            player: 1,
            display: "hall".into()
        }
    );
    // Greeted again: aboard already, and the controller comes again.
    assert_eq!(phone.hello(VERSION, SEAT), ToPhone::Welcome { player: 1 });
    assert_eq!(phone.next(), ToPhone::Controller(turn()));
    phone.state(r#"{"turn":[0,false]}"#);
    phone.state(r#"{"turn":[1,true]}"#);
    assert_eq!(next(&mut phone, &input), turned(1, 1.0));
    // Held: nothing more, however often the state comes.
    for _ in 0..5 {
        phone.state(r#"{"turn":[1,true]}"#);
    }
    quiet(&mut phone, &input);
    phone.state(r#"{"turn":[1,false]}"#);
    assert_eq!(next(&mut phone, &input), turned(1, 0.0));
    gangway.stop(served);
}

#[test]
fn a_phone_that_comes_back_is_the_same_player() {
    let (gangway, input) = Gangway::new();
    let (mut first, first_served) = gangway.connect();
    assert_eq!(first.hello(VERSION, SEAT), ToPhone::Welcome { player: 1 });
    let (mut other, other_served) = gangway.connect();
    assert_eq!(
        other.hello(VERSION, "another0seat0abc"),
        ToPhone::Welcome { player: 2 }
    );
    // The page reloaded: a new connection with the seat it keeps.
    let (mut again, again_served) = gangway.connect();
    assert_eq!(again.hello(VERSION, SEAT), ToPhone::Welcome { player: 1 });
    // Each connection comes aboard.
    let mut aboard = Vec::new();
    while aboard.len() < 3 {
        if let Hail::Aboard { player, .. } = next(&mut again, &input) {
            aboard.push(player);
        }
    }
    assert_eq!(aboard, [1, 2, 1]);
    gangway.stop(again_served);
    first_served.join().unwrap();
    other_served.join().unwrap();
}

#[test]
fn the_phone_gets_each_new_controller() {
    let (gangway, _input) = Gangway::new();
    let (mut phone, served) = gangway.connect();
    phone.hello(VERSION, SEAT);
    assert_eq!(phone.next(), ToPhone::Controller(turn()));
    gangway.board.post(Controller::default());
    assert_eq!(phone.next(), ToPhone::Controller(Controller::default()));
    gangway.stop(served);
}

#[test]
fn controls_the_game_does_not_have_are_ignored() {
    let (gangway, input) = Gangway::new();
    let (mut phone, served) = gangway.connect();
    phone.hello(VERSION, SEAT);
    assert!(matches!(next(&mut phone, &input), Hail::Aboard { .. }));
    phone.state(r#"{"fire":[3,false]}"#);
    quiet(&mut phone, &input);
    gangway.stop(served);
}

#[test]
fn an_old_page_or_a_bad_seat_is_refused_and_its_presses_ignored() {
    let (gangway, input) = Gangway::new();
    let (mut phone, served) = gangway.connect();
    assert!(matches!(
        phone.hello(VERSION + 1, SEAT),
        ToPhone::Refused { .. }
    ));
    assert!(matches!(
        phone.hello(VERSION, "short"),
        ToPhone::Refused { .. }
    ));
    phone.state(r#"{"turn":[1,false]}"#);
    quiet(&mut phone, &input);
    assert!(phone.said.is_empty(), "{:?}", phone.said);
    gangway.stop(served);
}

#[test]
fn presses_before_the_greeting_are_ignored() {
    let (gangway, input) = Gangway::new();
    let (mut phone, served) = gangway.connect();
    phone.state(r#"{"turn":[1,false]}"#);
    quiet(&mut phone, &input);
    assert_eq!(phone.hello(VERSION, SEAT), ToPhone::Welcome { player: 1 });
    assert!(matches!(next(&mut phone, &input), Hail::Aboard { .. }));
    gangway.stop(served);
}

#[test]
fn ends_when_the_captain_is_gone() {
    let (gangway, input) = Gangway::new();
    let (mut phone, served) = gangway.connect();
    phone.hello(VERSION, SEAT);
    drop(input);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !served.is_finished() {
        assert!(Instant::now() < deadline, "gangway kept serving");
        phone.state(r#"{"turn":[1,false]}"#);
        phone.link.poll(Duration::from_millis(20)).unwrap();
    }
    served.join().unwrap();
}

#[test]
fn a_bad_offer_is_an_error() {
    assert!(Link::answer(LOCAL, "not an offer").is_err());
}
