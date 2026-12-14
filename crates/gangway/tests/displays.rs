//! The captain gets its displays and its games from harbour (ADR 30,
//! ADR 32): the dock hands it each list first, and again as soon as an
//! admin changes it.

mod common;

use std::net::TcpListener;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use common::TestKey;
use gangway::board::Board;
use gangway::dock::{self, Dock, Signer};
use gangway::{Deck, Handed};
use harbour::displays::Fields;
use harbour::{Harbour, Limits, Settings, Timing};
use pixelgischt::display::Listing;
use pixelgischt::games::Games;
use pixelgischt::loader::Reference;

#[test]
fn the_captain_gets_the_list_and_each_change_of_it() {
    let key = TestKey::new();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.local_addr().unwrap());
    // A long wait for offers: the change must end it.
    let harbour = Harbour::single(
        Settings {
            forwarded: false,
            timing: Timing {
                answer: Duration::from_secs(10),
                dock: Duration::from_secs(20),
                ..Timing::default()
            },
            limits: Limits::default(),
            github: harbour::GITHUB.into(),
        },
        &key.public_key(),
    );
    {
        let harbour = Arc::clone(&harbour);
        thread::spawn(move || harbour::serve(server, &harbour));
    }
    let stop = Arc::new(AtomicBool::new(false));
    let (to_captain, listings) = mpsc::channel::<Listing>();
    let (games_to_captain, games) = mpsc::channel::<Games>();
    {
        let stop = Arc::clone(&stop);
        thread::spawn(move || {
            let dock = Dock::new(&base, key).unwrap();
            let deck: Deck = Arc::new(|_| Handed::Taken);
            let listed = move |listing| {
                let _ = to_captain.send(listing);
            };
            let offered = move |list| {
                let _ = games_to_captain.send(list);
            };
            let board = Arc::new(Board::new());
            dock::run(
                &dock,
                &|| Some(IpAddr::V4(Ipv4Addr::LOCALHOST)),
                &board,
                &deck,
                &listed,
                &offered,
                &stop,
            );
        });
    }
    let first = listings.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(first.displays.len(), 2);
    assert_eq!(first.displays[0].address, "10.0.0.5:1337");
    let fields = Fields {
        name: "cellar".into(),
        address: "[fd00::7]:1337".into(),
        title: "Keller".into(),
        description: String::new(),
    };
    harbour.add_display("main", &fields).unwrap();
    let second = listings.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_ne!(second.version, first.version);
    assert_eq!(second.displays[2].name, "cellar");
    // The games likewise, none at first.
    let first = games.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(first.games.is_empty());
    let checked = harbour::games::Checked {
        reference: Reference::parse("anna/games/race@main").unwrap(),
        commit: "0123456789abcdef0123456789abcdef01234567".into(),
        name: "Race".into(),
        players: [2, 4],
        about: pixelgischt::quarters::About::default(),
    };
    let id = harbour.add_game(&checked, false).unwrap();
    let second = games.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_ne!(second.version, first.version);
    assert_eq!(second.games[0].id, id);
    assert_eq!(
        second.games[0].reference,
        "anna/games/race@0123456789abcdef0123456789abcdef01234567"
    );
    // Nothing new while nothing changes: neither list.
    assert!(listings.recv_timeout(Duration::from_millis(500)).is_err());
    assert!(games.try_recv().is_err());
    stop.store(true, Ordering::Relaxed);
}
