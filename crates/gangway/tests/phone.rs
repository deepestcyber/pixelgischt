//! A phone connects to gangway over WebRTC, is greeted by its ticket, gets
//! the game's controller, layout, settings and images, and its controls
//! become input once per tick.

// `allow-unwrap-in-tests` covers `#[test]` functions only, not the helper.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use common::{LOCAL, Phone};
use gangway::board::{Board, Tickets};
use gangway::link::Link;
use gangway::phone::{
    self, AboutInfo, BOARDING, CHUNK, ICON, IconInfo, MAX_ENDS, MAX_MESSAGE, MAX_RATE, PhoneError,
    PictureInfo, ToPhone, VERSION,
};
use gangway::{Deck, Hail, Handed};
use pixelgischt::controller::{
    Change, Control, Controller, Kind, Layout, MOTION, Orientation, Picture, Rig, Setting, Value,
};
use pixelgischt::game::Input;
use pixelgischt::quarters::{About, Phase, Request, Status};
use pixelgischt::stats::{Numbers, Stats};
use pixelgischt::telemetry::Reach;

const TICKET: &str = "ticket0123456789";

/// The operator ticket harbour redeems, for admin anna: 32 bytes in hex,
/// as harbour makes them.
const GOOD: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

/// One of the same form harbour does not know.
const UNKNOWN: &str = "ffeeddccbbaa99887766554433221100ffeeddccbbaa99887766554433221100";

fn control(name: &str, kind: Kind) -> Control {
    Control {
        name: name.into(),
        kind,
        label: String::new(),
        colour: String::new(),
        area: [0.0, 0.0, 100.0, 50.0],
        range: [-1.0, 1.0],
        spring: false,
    }
}

/// A controller of one layout, `main`, with one button, `turn`.
fn turn() -> Controller {
    Controller {
        layouts: vec![Layout {
            name: "main".into(),
            orientation: Orientation::Portrait,
            fallback: None,
            controls: vec![control("turn", Kind::Button)],
        }],
    }
}

/// Layouts `wheel`, with a wheel and falling back to `touch`, with a
/// rocker; both show the bar `hull`.
fn ship() -> Controller {
    let layout = |name: &str, rudder, fallback: Option<&str>| Layout {
        name: name.into(),
        orientation: Orientation::Landscape,
        fallback: fallback.map(Into::into),
        controls: vec![control("rudder", rudder), control("hull", Kind::Bar)],
    };
    Controller {
        layouts: vec![
            layout("wheel", Kind::Wheel, Some("touch")),
            layout("touch", Kind::Rocker, None),
        ],
    }
}

/// What the phones of one gangway share.
struct Gangway {
    board: Arc<Board>,
    tickets: Arc<Tickets>,
    deck: Deck,
    stop: Arc<AtomicBool>,
    /// How often gangway asked harbour to redeem a ticket.
    asked: Arc<std::sync::atomic::AtomicUsize>,
}

impl Gangway {
    /// A gangway whose captain posted `controller`, and the input it
    /// passes on.
    fn new(controller: Controller, pictures: Vec<Picture>) -> (Gangway, mpsc::Receiver<Hail>) {
        Gangway::with_room(controller, pictures, true)
    }

    /// The same, with a captain whose game loop has no room for input
    /// unless `room`: input is passed on, but gangway hears it was dropped.
    fn with_room(
        controller: Controller,
        pictures: Vec<Picture>,
        room: bool,
    ) -> (Gangway, mpsc::Receiver<Hail>) {
        let board = Arc::new(Board::new());
        board.welcome(50);
        board.post(controller, pictures);
        let (hails, input) = mpsc::channel();
        let gangway = Gangway {
            board,
            tickets: Arc::new(Tickets::new()),
            deck: Arc::new(move |hail| {
                let full = !room && matches!(&hail, Hail::Input(i) if i.control != MOTION);
                match hails.send(hail) {
                    Err(_) => Handed::Gone,
                    Ok(()) if full => Handed::Dropped,
                    Ok(()) => Handed::Taken,
                }
            }),
            stop: Arc::new(AtomicBool::new(false)),
            asked: Arc::default(),
        };
        (gangway, input)
    }

    /// A phone connected to this gangway at the hall, and the thread that
    /// serves it.
    fn connect(&self) -> (Phone, thread::JoinHandle<()>) {
        let (phone, served) = self.connect_for_result();
        (
            phone,
            thread::spawn(move || served.join().unwrap().unwrap()),
        )
    }

    /// A phone connected to this gangway at the hall, and the thread that
    /// serves it, which ends with what serving it came to.
    fn connect_for_result(&self) -> (Phone, thread::JoinHandle<Result<(), PhoneError>>) {
        let (mut phone, offer) = Phone::new();
        let (link, answer) = Link::answer(LOCAL, &offer).unwrap();
        let served = self.serve(link);
        phone.accept(&answer);
        phone.open();
        (phone, served)
    }

    /// Serves `link` at the hall, in a thread that ends with what serving
    /// it came to.
    fn serve(&self, link: Link) -> thread::JoinHandle<Result<(), PhoneError>> {
        let (board, tickets, deck, stop, asked) = (
            Arc::clone(&self.board),
            Arc::clone(&self.tickets),
            Arc::clone(&self.deck),
            Arc::clone(&self.stop),
            Arc::clone(&self.asked),
        );
        thread::spawn(move || {
            let operator = |ticket: &str| {
                asked.fetch_add(1, Ordering::Relaxed);
                (ticket == GOOD).then(|| "anna".to_string())
            };
            phone::serve(link, "hall", &board, &tickets, &deck, &operator, &stop)
        })
    }

    fn stop(&self, served: thread::JoinHandle<()>) {
        self.stop.store(true, Ordering::Relaxed);
        served.join().unwrap();
    }
}

/// The next hail, while the phone keeps its link going; with `motion`, also
/// the phone's motion sensor as input. What gangway measured is skipped.
fn hail(phone: &mut Phone, input: &mpsc::Receiver<Hail>, motion: bool) -> Hail {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(hail) = input.try_recv() {
            if matches!(hail, Hail::Telemetry(_)) {
                continue;
            }
            let sensor = matches!(&hail, Hail::Input(i) if i.control == MOTION);
            if motion || !sensor {
                return hail;
            }
            continue;
        }
        assert!(Instant::now() < deadline, "no input came");
        phone.link.poll(Duration::from_millis(10)).unwrap();
    }
}

/// The next hail but the motion sensor.
fn next(phone: &mut Phone, input: &mpsc::Receiver<Hail>) -> Hail {
    hail(phone, input, false)
}

/// Nothing comes for a while, but perhaps the motion sensor.
fn quiet(phone: &mut Phone, input: &mpsc::Receiver<Hail>) {
    for _ in 0..20 {
        phone.link.poll(Duration::from_millis(10)).unwrap();
    }
    while let Ok(hail) = input.try_recv() {
        assert!(
            matches!(&hail, Hail::Input(i) if i.control == MOTION)
                || matches!(hail, Hail::Telemetry(_)),
            "{hail:?}"
        );
    }
}

fn event(player: u32, control: &str, value: f32) -> Hail {
    Hail::Input(Input {
        player,
        control: control.into(),
        value,
    })
}

#[test]
fn the_player_comes_aboard_and_presses_become_input() {
    let (gangway, input) = Gangway::new(turn(), vec![]);
    let (mut phone, served) = gangway.connect();
    assert_eq!(phone.hello(VERSION, TICKET), ToPhone::Welcome { player: 1 });
    assert_eq!(
        phone.next(),
        ToPhone::Game {
            controller: turn(),
            pictures: vec![]
        }
    );
    assert_eq!(phone.next(), ToPhone::Layout(Some("main".into())));
    assert_eq!(
        next(&mut phone, &input),
        Hail::Aboard {
            player: 1,
            display: "hall".into(),
            name: "Player 1".into(),
        }
    );
    // The game learns that the phone has no motion sensor.
    assert_eq!(hail(&mut phone, &input, true), event(1, MOTION, 0.0));
    // Greeted again: aboard already, and the game comes again.
    assert_eq!(phone.hello(VERSION, TICKET), ToPhone::Welcome { player: 1 });
    phone.game();
    phone.state(r#"{"turn":[0,false]}"#);
    phone.state(r#"{"turn":[1,true]}"#);
    assert_eq!(next(&mut phone, &input), event(1, "turn", 1.0));
    // Held: nothing more, however often the state comes.
    for _ in 0..5 {
        phone.state(r#"{"turn":[1,true]}"#);
    }
    quiet(&mut phone, &input);
    phone.state(r#"{"turn":[1,false]}"#);
    assert_eq!(next(&mut phone, &input), event(1, "turn", 0.0));
    gangway.stop(served);
}

#[test]
fn a_page_that_measures_itself_plays_as_before() {
    let (gangway, input) = Gangway::new(turn(), vec![]);
    let (mut phone, served) = gangway.connect();
    assert_eq!(phone.hello(VERSION, TICKET), ToPhone::Welcome { player: 1 });
    phone.game();
    assert!(matches!(next(&mut phone, &input), Hail::Aboard { .. }));
    // Its report on ctl changes nothing for the game.
    phone.say(r#"{"report":{"frames":60,"sent":58.5,"buffered":0,"rtt":12.5,"hidden":false}}"#);
    phone.state_at(r#"{"turn":[0,false]}"#, 1000.0);
    phone.state_at(r#"{"turn":[1,true]}"#, 1016.7);
    assert_eq!(next(&mut phone, &input), event(1, "turn", 1.0));
    phone.say(r#"{"report":{"frames":0,"sent":0,"hidden":true}}"#);
    quiet(&mut phone, &input);
    gangway.stop(served);
}

/// The next sample gangway took of the phone, while the phone keeps its
/// link going.
fn sample(phone: &mut Phone, input: &mpsc::Receiver<Hail>) -> gangway::meter::Sample {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(Hail::Telemetry(sample)) = input.try_recv() {
            return sample;
        }
        assert!(Instant::now() < deadline, "no sample came");
        phone.link.poll(Duration::from_millis(10)).unwrap();
    }
}

#[test]
fn gangway_measures_the_phone_once_a_second() {
    let (gangway, input) = Gangway::with_room(turn(), vec![], false);
    let (mut phone, served) = gangway.connect();
    assert_eq!(phone.hello(VERSION, TICKET), ToPhone::Welcome { player: 1 });
    phone.game();
    // Before the first full second: nothing measured yet, or an empty one.
    let first = sample(&mut phone, &input);
    assert_eq!(first.player, 1);
    let report = r#"{"report":{"frames":60,"sent":58,"buffered":300,"rtt":12.5,"hidden":false}}"#;
    phone.say(report);
    // The phone's clock is far ahead of gangway's; that does not count.
    phone.state_at(r#"{"turn":[0,false]}"#, 50_000.0);
    phone.seq += 2;
    phone.state_at(r#"{"turn":[1,true]}"#, 50_016.0);
    // Summed over the samples it took, should the states fall into two.
    let mut measured = sample(&mut phone, &input);
    while measured.received < 2 || measured.report.is_none() || measured.dropped == 0 {
        let more = sample(&mut phone, &input);
        measured.received += more.received;
        measured.lost += more.lost;
        measured.stale += more.stale;
        measured.dropped += more.dropped;
        measured.delay = measured.delay.or(more.delay);
        measured.report = measured.report.or(more.report);
    }
    assert_eq!(measured.player, 1);
    assert_eq!(measured.received, 2);
    // The two states left out between them.
    assert_eq!(measured.lost, 2);
    assert_eq!(measured.stale, 0);
    // The press found no room in the captain's game loop.
    assert_eq!(measured.dropped, 1, "{measured:?}");
    let delay = measured.delay.expect("states with the phone's time");
    // Not the phone's 50 seconds ahead; a busy machine may add a few.
    assert!(delay.max >= 0.0 && delay.max < 10_000.0, "{delay:?}");
    let report = measured.report.expect("the phone's report");
    assert_eq!((report.buffered, report.rtt), (300, Some(12.5)));
    gangway.stop(served);
}

#[test]
fn the_player_names_themself_asks_and_sees_the_state_of_play() {
    let (gangway, input) = Gangway::new(turn(), vec![]);
    let (mut phone, served) = gangway.connect();
    phone.say(&format!(
        r#"{{"hello":{{"version":{VERSION},"ticket":"{TICKET}","name":" Anna\u0007 "}}}}"#
    ));
    assert_eq!(phone.next(), ToPhone::Welcome { player: 1 });
    phone.game();
    // The state of play, as the captain posted it: none yet.
    assert_eq!(phone.status(), Status::default());
    let aboard = |name: &str| Hail::Aboard {
        player: 1,
        display: "hall".into(),
        name: name.into(),
    };
    assert_eq!(next(&mut phone, &input), aboard("Anna"));
    phone.say(r#"{"name":"Captain Herrings X"}"#);
    assert_eq!(next(&mut phone, &input), aboard("Captain Herrings"));
    phone.say(r#"{"name":""}"#);
    assert_eq!(next(&mut phone, &input), aboard("Player 1"));
    phone.say(r#"{"request":{"open":"race"}}"#);
    assert_eq!(
        next(&mut phone, &input),
        Hail::Request {
            player: 1,
            request: Request::Open("race".into())
        }
    );
    let lobby = Status {
        display: "hall".into(),
        games: vec![],
        phase: Phase::Lobby {
            game: "race".into(),
            display: "hall".into(),
            opener: 1,
            seats: vec![],
            invited: vec![],
            settings: [("laps".to_string(), 1)].into(),
        },
        queue: vec![],
        ..Status::default()
    };
    gangway.board.status(lobby.clone());
    assert_eq!(phone.status(), lobby);
    gangway.stop(served);
}

#[test]
fn names_and_requests_before_the_greeting_are_ignored() {
    let (gangway, input) = Gangway::new(turn(), vec![]);
    let (mut phone, served) = gangway.connect();
    phone.say(r#"{"name":"Anna"}"#);
    phone.say(r#"{"request":"join"}"#);
    quiet(&mut phone, &input);
    gangway.stop(served);
}

#[test]
fn a_phone_that_comes_back_is_the_same_player() {
    let (gangway, input) = Gangway::new(turn(), vec![]);
    let (mut first, first_served) = gangway.connect();
    assert_eq!(first.hello(VERSION, TICKET), ToPhone::Welcome { player: 1 });
    let (mut other, other_served) = gangway.connect();
    assert_eq!(
        other.hello(VERSION, "another0ticket00"),
        ToPhone::Welcome { player: 2 }
    );
    // The page reloaded: a new connection with the ticket it keeps.
    let (mut again, again_served) = gangway.connect();
    assert_eq!(again.hello(VERSION, TICKET), ToPhone::Welcome { player: 1 });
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

fn rig(changes: &[Change]) -> Rig {
    let mut rig = Rig::default();
    for change in changes {
        rig.apply(change);
    }
    rig
}

fn hull(player: Option<u32>, value: f32) -> Change {
    Change::Set {
        player,
        control: "hull".into(),
        setting: Setting {
            value: Some(Value::Number(value)),
            ..Setting::default()
        },
    }
}

#[test]
fn the_phone_gets_each_new_game_layout_and_setting() {
    let (gangway, _input) = Gangway::new(turn(), vec![]);
    let (mut phone, served) = gangway.connect();
    phone.hello(VERSION, TICKET);
    phone.game();
    gangway.board.post(ship(), vec![]);
    assert_eq!(
        phone.next(),
        ToPhone::Game {
            controller: ship(),
            pictures: vec![]
        }
    );
    // No motion sensor: the fallback.
    assert_eq!(phone.next(), ToPhone::Layout(Some("touch".into())));
    gangway
        .board
        .rig(rig(&[hull(None, 1.0), hull(Some(2), 0.5)]));
    let set = |value| {
        ToPhone::Set(BTreeMap::from([(
            "hull".to_string(),
            Setting {
                value: Some(Value::Number(value)),
                ..Setting::default()
            },
        )]))
    };
    assert_eq!(phone.next(), set(1.0));
    // Player 2's own value is not for player 1.
    gangway.board.rig(rig(&[
        hull(None, 1.0),
        hull(Some(2), 0.5),
        hull(Some(1), 0.25),
    ]));
    assert_eq!(phone.next(), set(0.25));
    gangway.board.rig(rig(&[
        hull(None, 1.0),
        hull(Some(1), 0.25),
        Change::Layout {
            player: None,
            name: "touch".into(),
        },
    ]));
    // The same layout and settings: nothing new to say.
    gangway.board.rig(rig(&[
        hull(None, 0.75),
        Change::Layout {
            player: None,
            name: "touch".into(),
        },
    ]));
    assert_eq!(phone.next(), set(0.75));
    assert!(phone.said.is_empty(), "{:?}", phone.said);
    gangway.stop(served);
}

#[test]
fn a_motion_sensor_brings_the_wheel() {
    let (gangway, input) = Gangway::new(ship(), vec![]);
    let (mut phone, served) = gangway.connect();
    phone.hello_with(VERSION, TICKET, true);
    phone.next();
    assert_eq!(phone.next(), ToPhone::Layout(Some("wheel".into())));
    next(&mut phone, &input);
    assert_eq!(hail(&mut phone, &input, true), event(1, MOTION, 1.0));
    // The player takes the permission back: the fallback.
    phone.say(r#"{"motion":false}"#);
    assert_eq!(phone.next(), ToPhone::Layout(Some("touch".into())));
    assert_eq!(hail(&mut phone, &input, true), event(1, MOTION, 0.0));
    // The rocker steers; the wheel's name is the same.
    phone.state_with(r#"{}"#, r#"{"rudder":-1}"#);
    assert_eq!(next(&mut phone, &input), event(1, "rudder", -1.0));
    gangway.stop(served);
}

/// The names of the binary messages that came, each once, in order.
fn chunk_names(phone: &Phone) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for chunk in &phone.chunks {
        let len = usize::from(chunk[0]);
        let name = String::from_utf8(chunk[1..1 + len].to_vec()).unwrap();
        if names.last() != Some(&name) {
            names.push(name);
        }
    }
    names
}

#[test]
fn the_phone_gets_what_the_games_say_of_themselves_once() {
    let icon: Vec<u8> = (0..CHUNK + 3).map(|i| (i % 251) as u8).collect();
    let picture = Picture {
        name: "ship".into(),
        frames: 1,
        png: vec![1, 2, 3],
    };
    let (gangway, _input) = Gangway::new(turn(), vec![picture.clone()]);
    let race = About {
        description: "Round the buoys.".into(),
        authors: vec!["Anna".into()],
        instructions: "Tilt to steer.\nPress to fire.".into(),
        icon: Some(Arc::new(icon.clone())),
        version: Some("1.1".into()),
        changelog: Some("# 1.1\n- Faster.".into()),
    };
    gangway.board.about(vec![
        ("7".into(), race.clone()),
        ("tracer".into(), About::default()),
    ]);
    let (mut phone, served) = gangway.connect();
    phone.hello(VERSION, TICKET);
    phone.game();
    phone.pump_until(|p| !p.abouts.is_empty() && p.chunks.len() == 3);
    assert_eq!(
        phone.abouts[0],
        [
            AboutInfo {
                game: "7".into(),
                description: "Round the buoys.".into(),
                authors: vec!["Anna".into()],
                instructions: "Tilt to steer.\nPress to fire.".into(),
                icon: Some(IconInfo { size: icon.len() }),
                // The changelog only when asked for.
                version: Some("1.1".into()),
                changelog: true,
            },
            AboutInfo {
                game: "tracer".into(),
                description: String::new(),
                authors: Vec::new(),
                instructions: String::new(),
                icon: None,
                version: None,
                changelog: false,
            },
        ]
    );
    // The icon comes in chunks like a picture, named so that no picture
    // is taken for it.
    assert_eq!(chunk_names(&phone), [format!("{ICON}7"), "ship".into()]);
    let got: Vec<u8> = phone
        .chunks
        .iter()
        .filter(|c| c[1..].starts_with(ICON.as_bytes()))
        .flat_map(|c| c[1 + ICON.len() + 1 + 8..].to_vec())
        .collect();
    assert_eq!(got, icon);
    // Not again with the state of play or a new game.
    gangway.board.status(Status {
        display: "hall".into(),
        ..Status::default()
    });
    phone.pump_until(|p| p.statuses.iter().any(|s| s.display == "hall"));
    gangway.board.post(ship(), vec![picture]);
    assert!(matches!(phone.next(), ToPhone::Game { .. }));
    phone.pump_until(|p| p.chunks.len() == 4);
    thread::sleep(Duration::from_millis(200));
    phone.pump_until(|_| true);
    assert_eq!(phone.abouts.len(), 1);
    assert_eq!(chunk_names(&phone), [format!("{ICON}7"), "ship".into()]);
    // Again when it changes.
    gangway
        .board
        .about(vec![("7".into(), About { icon: None, ..race })]);
    phone.pump_until(|p| p.abouts.len() == 2);
    assert_eq!(phone.abouts[1].len(), 1);
    assert_eq!(phone.abouts[1][0].icon, None);
    // A changelog when asked for; nothing for a game without one, or none.
    phone.said.clear();
    phone.say(r#"{"changelog":"tracer"}"#);
    phone.say(r#"{"changelog":"nope"}"#);
    phone.say(r#"{"changelog":"7"}"#);
    assert_eq!(
        phone.next(),
        ToPhone::Changelog {
            game: "7".into(),
            text: "# 1.1\n- Faster.".into()
        }
    );
    thread::sleep(Duration::from_millis(200));
    phone.pump_until(|_| true);
    assert!(phone.said.is_empty(), "{:?}", phone.said);
    gangway.stop(served);
}

#[test]
fn the_phone_gets_the_crews_numbers_when_they_change() {
    let (gangway, _input) = Gangway::new(turn(), Vec::new());
    let stats = |scene| Stats {
        numbers: Numbers {
            scene,
            rate: 800_000,
            reach: Some(Reach::About(30_000)),
            sounded: Some(120),
            sailors: 4,
            pixels: 2_073_600,
        },
        ..Stats::default()
    };
    // None before the captain sends statistics.
    let (mut phone, served) = gangway.connect();
    phone.hello(VERSION, TICKET);
    phone.game();
    thread::sleep(Duration::from_millis(200));
    phone.pump_until(|_| true);
    assert!(phone.crews.is_empty());
    gangway.board.stats(stats(12_000));
    phone.pump_until(|p| !p.crews.is_empty());
    assert_eq!(phone.crews[0], stats(12_000).numbers);
    // Not again for the same numbers, nor with a new game.
    gangway.board.stats(stats(12_000));
    gangway.board.post(ship(), Vec::new());
    assert!(matches!(phone.next(), ToPhone::Game { .. }));
    thread::sleep(Duration::from_millis(200));
    phone.pump_until(|_| true);
    assert_eq!(phone.crews.len(), 1);
    gangway.board.stats(stats(13_000));
    phone.pump_until(|p| p.crews.len() == 2);
    assert_eq!(phone.crews[1].scene, 13_000);
    // A phone that comes later gets them after its welcome.
    let (mut late, served_late) = gangway.connect();
    late.hello(VERSION, "ticket9876543210");
    late.pump_until(|p| !p.crews.is_empty());
    assert_eq!(late.crews[0].scene, 13_000);
    gangway.stop(served_late);
    gangway.stop(served);
}

#[test]
fn the_phone_gets_the_pictures() {
    let png: Vec<u8> = (0..CHUNK * 2 + 5).map(|i| (i % 251) as u8).collect();
    let picture = Picture {
        name: "ship".into(),
        frames: 4,
        png: png.clone(),
    };
    let (gangway, _input) = Gangway::new(turn(), vec![picture]);
    let (mut phone, served) = gangway.connect();
    phone.hello(VERSION, TICKET);
    assert_eq!(
        phone.next(),
        ToPhone::Game {
            controller: turn(),
            pictures: vec![PictureInfo {
                name: "ship".into(),
                frames: 4,
                size: png.len()
            }]
        }
    );
    phone.pump_until(|p| p.chunks.len() == 3);
    // Each chunk: the name's length, the name, offset and size, the bytes.
    let got: Vec<u8> = phone
        .chunks
        .iter()
        .flat_map(|c| c[1 + 4 + 8..].to_vec())
        .collect();
    assert_eq!(got, png);
    gangway.stop(served);
}

#[test]
fn an_old_page_or_a_bad_ticket_is_refused_and_its_presses_ignored() {
    let (gangway, input) = Gangway::new(turn(), vec![]);
    let (mut phone, served) = gangway.connect();
    assert!(matches!(
        phone.hello(VERSION + 1, TICKET),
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
fn controls_the_layout_does_not_have_are_ignored() {
    let (gangway, input) = Gangway::new(turn(), vec![]);
    let (mut phone, served) = gangway.connect();
    phone.hello(VERSION, TICKET);
    assert!(matches!(next(&mut phone, &input), Hail::Aboard { .. }));
    phone.state(r#"{"fire":[3,false]}"#);
    quiet(&mut phone, &input);
    gangway.stop(served);
}

#[test]
fn presses_before_the_greeting_are_ignored() {
    let (gangway, input) = Gangway::new(turn(), vec![]);
    let (mut phone, served) = gangway.connect();
    phone.state(r#"{"turn":[1,false]}"#);
    quiet(&mut phone, &input);
    assert_eq!(phone.hello(VERSION, TICKET), ToPhone::Welcome { player: 1 });
    assert!(matches!(next(&mut phone, &input), Hail::Aboard { .. }));
    gangway.stop(served);
}

#[test]
fn ends_when_the_captain_is_gone() {
    let (gangway, input) = Gangway::new(turn(), vec![]);
    let (mut phone, served) = gangway.connect();
    phone.hello(VERSION, TICKET);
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

#[test]
fn only_an_operator_ticket_harbour_redeems_ends_the_game() {
    let (gangway, input) = Gangway::new(turn(), vec![]);
    let (mut phone, served) = gangway.connect();
    assert_eq!(phone.hello(VERSION, TICKET), ToPhone::Welcome { player: 1 });
    phone.game();
    assert!(matches!(next(&mut phone, &input), Hail::Aboard { .. }));
    // A plain end, or a ticket harbour does not know: nothing.
    phone.say(r#"{"request":"end"}"#);
    phone.say(&format!(r#"{{"end":"{UNKNOWN}"}}"#));
    quiet(&mut phone, &input);
    phone.say(&format!(r#"{{"end":"{GOOD}"}}"#));
    assert_eq!(
        next(&mut phone, &input),
        Hail::Request {
            player: 1,
            request: Request::End
        }
    );
    gangway.stop(served);
}

/// Keeps the phone's link going until the thread serving it ends, and what
/// it came to.
fn ended(phone: &mut Phone, served: thread::JoinHandle<Result<(), PhoneError>>) -> PhoneError {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !served.is_finished() {
        assert!(Instant::now() < deadline, "gangway kept serving");
        let _ = phone.link.poll(Duration::from_millis(10));
    }
    served.join().unwrap().unwrap_err()
}

#[test]
fn a_phone_that_sends_too_long_a_message_is_let_go() {
    let (gangway, input) = Gangway::new(turn(), vec![]);
    let (mut phone, served) = gangway.connect_for_result();
    assert_eq!(phone.hello(VERSION, TICKET), ToPhone::Welcome { player: 1 });
    assert!(matches!(next(&mut phone, &input), Hail::Aboard { .. }));
    // As long as may be: taken, and ignored.
    let name = "x".repeat(MAX_MESSAGE - r#"{"name":""}"#.len());
    phone.say(&format!(r#"{{"name":"{name}"}}"#));
    assert!(matches!(next(&mut phone, &input), Hail::Aboard { .. }));
    phone.say(&format!(r#"{{"name":"{name}x"}}"#));
    assert!(matches!(
        ended(&mut phone, served),
        PhoneError::TooLong(n) if n == MAX_MESSAGE + 1
    ));
}

#[test]
fn a_phone_that_floods_is_let_go() {
    let (gangway, input) = Gangway::new(turn(), vec![]);
    let (mut phone, served) = gangway.connect_for_result();
    assert_eq!(phone.hello(VERSION, TICKET), ToPhone::Welcome { player: 1 });
    assert!(matches!(next(&mut phone, &input), Hail::Aboard { .. }));
    // The page's state comes once a frame, but these come at once: four
    // times the limit, so that a second ending in the middle of them, or a
    // busy machine, still leaves one second over it. Where the limit lies
    // exactly is the rate's own test.
    for _ in 0..4 * MAX_RATE {
        phone.say(r#"{"motion":false}"#);
    }
    assert!(matches!(ended(&mut phone, served), PhoneError::Flood));
}

/// Waits for the thread serving a phone to end, at most `within`, and what
/// it came to; `phone`, if any, keeps its link going meanwhile.
fn ended_within(
    mut phone: Option<&mut Phone>,
    served: thread::JoinHandle<Result<(), PhoneError>>,
    within: Duration,
) -> Result<(), PhoneError> {
    let deadline = Instant::now() + within;
    while !served.is_finished() {
        assert!(Instant::now() < deadline, "gangway kept serving");
        match phone.as_mut() {
            Some(phone) => {
                let _ = phone.link.poll(Duration::from_millis(10));
            }
            None => thread::sleep(Duration::from_millis(10)),
        }
    }
    served.join().unwrap()
}

#[test]
fn an_offer_without_candidates_is_let_go_after_the_boarding_time() {
    let (gangway, _input) = Gangway::new(turn(), vec![]);
    // Such an offer has nothing to check, so its ICE never fails.
    let (_phone, offer) = Phone::new();
    let bare: String = offer
        .split_inclusive('\n')
        .filter(|line| !line.starts_with("a=candidate"))
        .collect();
    assert_ne!(bare, offer);
    let (link, _answer) = Link::answer(LOCAL, &bare).unwrap();
    let started = Instant::now();
    let served = gangway.serve(link);
    let came = ended_within(None, served, BOARDING + Duration::from_secs(5));
    assert!(matches!(came, Err(PhoneError::NotAboard)), "{came:?}");
    assert!(started.elapsed() >= BOARDING);
}

#[test]
fn a_phone_that_never_says_hello_is_let_go_after_the_boarding_time() {
    let (gangway, _input) = Gangway::new(turn(), vec![]);
    let (mut phone, served) = gangway.connect_for_result();
    let came = ended_within(Some(&mut phone), served, BOARDING + Duration::from_secs(5));
    assert!(matches!(came, Err(PhoneError::NotAboard)), "{came:?}");
}

#[test]
fn a_refused_phone_is_let_go_after_the_boarding_time() {
    let (gangway, _input) = Gangway::new(turn(), vec![]);
    let (mut phone, served) = gangway.connect_for_result();
    assert!(matches!(
        phone.hello(VERSION + 1, TICKET),
        ToPhone::Refused { .. }
    ));
    let came = ended_within(Some(&mut phone), served, BOARDING + Duration::from_secs(5));
    assert!(matches!(came, Err(PhoneError::NotAboard)), "{came:?}");
}

#[test]
fn a_player_aboard_stays_after_the_boarding_time() {
    let (gangway, input) = Gangway::new(turn(), vec![]);
    let (mut phone, served) = gangway.connect();
    assert_eq!(phone.hello(VERSION, TICKET), ToPhone::Welcome { player: 1 });
    phone.game();
    assert!(matches!(next(&mut phone, &input), Hail::Aboard { .. }));
    let after = Instant::now() + BOARDING + Duration::from_secs(1);
    while Instant::now() < after {
        phone.state(r#"{"turn":[0,false]}"#);
        phone.link.poll(Duration::from_millis(50)).unwrap();
        while input.try_recv().is_ok() {}
    }
    assert!(!served.is_finished());
    phone.state(r#"{"turn":[1,true]}"#);
    assert_eq!(next(&mut phone, &input), event(1, "turn", 1.0));
    gangway.stop(served);
}

#[test]
fn a_second_hello_with_another_ticket_takes_no_player() {
    let (gangway, input) = Gangway::new(turn(), vec![]);
    let (mut phone, served) = gangway.connect();
    assert_eq!(phone.hello(VERSION, TICKET), ToPhone::Welcome { player: 1 });
    assert!(matches!(
        next(&mut phone, &input),
        Hail::Aboard { player: 1, .. }
    ));
    // The game follows the welcome, perhaps only after the next hello;
    // taken first, so that the answers to those come next.
    phone.game();
    for i in 0..3 {
        let said = phone.hello(VERSION, &format!("another0ticket0{i}"));
        assert!(matches!(said, ToPhone::Refused { .. }), "{said:?}");
    }
    // The connection's own ticket still counts, and it is the same player.
    assert_eq!(phone.hello(VERSION, TICKET), ToPhone::Welcome { player: 1 });
    phone.game();
    phone.state(r#"{"turn":[1,true]}"#);
    assert_eq!(next(&mut phone, &input), event(1, "turn", 1.0));
    // The next new ticket is the second player: the refused took none.
    let (mut other, other_served) = gangway.connect();
    assert_eq!(
        other.hello(VERSION, "fresh0ticket0000"),
        ToPhone::Welcome { player: 2 }
    );
    gangway.stop(other_served);
    served.join().unwrap();
}

#[test]
fn an_old_page_takes_no_player() {
    let (gangway, _input) = Gangway::new(turn(), vec![]);
    let (mut old, old_served) = gangway.connect();
    assert!(matches!(
        old.hello(VERSION + 1, "old0page0ticket0"),
        ToPhone::Refused { .. }
    ));
    let (mut phone, served) = gangway.connect();
    assert_eq!(phone.hello(VERSION, TICKET), ToPhone::Welcome { player: 1 });
    gangway.stop(served);
    old_served.join().unwrap();
}

#[test]
fn a_ticket_of_the_wrong_form_is_not_taken_to_harbour() {
    let (gangway, input) = Gangway::new(turn(), vec![]);
    let (mut phone, served) = gangway.connect();
    assert_eq!(phone.hello(VERSION, TICKET), ToPhone::Welcome { player: 1 });
    assert!(matches!(next(&mut phone, &input), Hail::Aboard { .. }));
    let long = "a".repeat(4000);
    for bad in ["made-up", &GOOD[1..], &GOOD.to_uppercase(), &long] {
        phone.say(&format!(r#"{{"end":"{bad}"}}"#));
    }
    quiet(&mut phone, &input);
    assert_eq!(gangway.asked.load(Ordering::Relaxed), 0);
    gangway.stop(served);
}

#[test]
fn a_phone_has_a_few_tries_to_end() {
    let (gangway, input) = Gangway::new(turn(), vec![]);
    let (mut phone, served) = gangway.connect();
    assert_eq!(phone.hello(VERSION, TICKET), ToPhone::Welcome { player: 1 });
    assert!(matches!(next(&mut phone, &input), Hail::Aboard { .. }));
    for _ in 0..MAX_ENDS + 5 {
        phone.say(&format!(r#"{{"end":"{UNKNOWN}"}}"#));
    }
    quiet(&mut phone, &input);
    assert_eq!(gangway.asked.load(Ordering::Relaxed), MAX_ENDS as usize);
    // Its tries spent, not even a good ticket goes to harbour.
    phone.say(&format!(r#"{{"end":"{GOOD}"}}"#));
    quiet(&mut phone, &input);
    assert_eq!(gangway.asked.load(Ordering::Relaxed), MAX_ENDS as usize);
    gangway.stop(served);
}
