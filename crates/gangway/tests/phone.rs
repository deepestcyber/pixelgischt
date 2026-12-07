//! A phone connects to gangway over WebRTC, is greeted, and its presses
//! become input.

// `allow-unwrap-in-tests` covers `#[test]` functions only, not the helper.
#![allow(clippy::unwrap_used)]

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use common::{LOCAL, Phone};
use gangway::link::Link;
use gangway::phone::{self, ToPhone, VERSION};
use pixelgischt::game::Input;
use pixelgischt::gangway::Hail;

/// A phone connected to a gangway that serves it as player `player`, at
/// the hall.
fn connect(
    player: u32,
) -> (
    Phone,
    mpsc::Receiver<Hail>,
    Arc<AtomicBool>,
    thread::JoinHandle<()>,
) {
    let (mut phone, offer) = Phone::new();
    let (link, answer) = Link::answer(LOCAL, &offer).unwrap();
    let (send, input) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let served = {
        let stop = Arc::clone(&stop);
        thread::spawn(move || phone::serve(link, player, "hall", &send, &stop).unwrap())
    };
    phone.accept(&answer);
    phone.open();
    (phone, input, stop, served)
}

#[test]
fn the_player_comes_aboard_and_presses_become_input() {
    let (mut phone, input, stop, served) = connect(7);
    assert_eq!(phone.hello(VERSION), ToPhone::Welcome { player: 7 });
    assert_eq!(
        input.recv_timeout(Duration::from_secs(5)).unwrap(),
        Hail::Aboard {
            player: 7,
            display: "hall".into()
        }
    );
    // Greeted again: aboard already.
    assert_eq!(phone.hello(VERSION), ToPhone::Welcome { player: 7 });
    phone.state(r#"{"turn":0}"#);
    phone.state(r#"{"turn":1}"#);
    let wait = Duration::from_secs(5);
    let deadline = Instant::now() + wait;
    let event = loop {
        if let Ok(event) = input.try_recv() {
            break event;
        }
        assert!(Instant::now() < deadline, "no input came");
        phone.link.poll(Duration::from_millis(20)).unwrap();
    };
    assert_eq!(
        event,
        Hail::Input(Input {
            player: 7,
            control: "turn".into(),
            value: 1.0
        })
    );
    stop.store(true, Ordering::Relaxed);
    served.join().unwrap();
}

#[test]
fn an_old_page_is_refused_and_its_presses_ignored() {
    let (mut phone, input, stop, served) = connect(1);
    assert!(matches!(phone.hello(VERSION + 1), ToPhone::Refused { .. }));
    phone.state(r#"{"turn":1}"#);
    for _ in 0..20 {
        phone.link.poll(Duration::from_millis(10)).unwrap();
    }
    assert!(input.try_recv().is_err());
    stop.store(true, Ordering::Relaxed);
    served.join().unwrap();
}

#[test]
fn presses_before_the_greeting_are_ignored() {
    let (mut phone, input, stop, served) = connect(1);
    phone.state(r#"{"turn":1}"#);
    for _ in 0..20 {
        phone.link.poll(Duration::from_millis(10)).unwrap();
    }
    assert!(input.try_recv().is_err());
    assert_eq!(phone.hello(VERSION), ToPhone::Welcome { player: 1 });
    assert!(matches!(
        input.recv_timeout(Duration::from_secs(5)),
        Ok(Hail::Aboard { .. })
    ));
    stop.store(true, Ordering::Relaxed);
    served.join().unwrap();
}

#[test]
fn ends_when_the_captain_is_gone() {
    let (mut phone, input, _stop, served) = connect(1);
    phone.hello(VERSION);
    drop(input);
    phone.state(r#"{"turn":1}"#);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !served.is_finished() {
        assert!(Instant::now() < deadline, "gangway kept serving");
        phone.link.poll(Duration::from_millis(20)).unwrap();
    }
    served.join().unwrap();
}

#[test]
fn a_bad_offer_is_an_error() {
    assert!(Link::answer(LOCAL, "not an offer").is_err());
}
