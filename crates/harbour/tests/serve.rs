//! harbour over HTTP: a phone's offer reaches gangway with its display, the
//! answer comes back, and everything else is turned away.

mod common;

use std::net::TcpListener;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use common::Captain;
use harbour::db::Database;
use harbour::displays::{self, Fields};
use harbour::installations;
use harbour::{Harbour, Limits, MAX_BODY, Settings, Timing};
use pixelgischt::login::{pin, write_pin};
use serde_json::{Value, json};
use ureq::Agent;

/// Gangway's request for offers.
const DOCK: &str = "/api/dock";

fn start(timing: Timing) -> (String, String) {
    start_with(timing, Limits::default(), false)
}

/// harbour with one installation and its displays hall and foyer, and its
/// captain's session.
fn start_with(timing: Timing, limits: Limits, forwarded: bool) -> (String, String) {
    let (base, session, _) = start_harbour_with(timing, limits, forwarded);
    (base, session)
}

/// The same, with harbour itself.
fn start_harbour(timing: Timing) -> (String, String, Arc<Harbour>) {
    start_harbour_with(timing, Limits::default(), false)
}

fn start_harbour_with(
    timing: Timing,
    limits: Limits,
    forwarded: bool,
) -> (String, String, Arc<Harbour>) {
    let server = TcpListener::bind("127.0.0.1:0").expect("a free port");
    let addr = server.local_addr().expect("an address");
    let captain = Captain::new();
    let harbour = Harbour::single(
        Settings {
            forwarded,
            timing,
            limits,
            github: harbour::GITHUB.into(),
        },
        &captain.public(),
    );
    {
        let harbour = Arc::clone(&harbour);
        thread::spawn(move || harbour::serve(server, &harbour));
    }
    let base = format!("http://{addr}");
    let session = captain.log_in(&base);
    (base, session, harbour)
}

fn agent() -> Agent {
    Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into()
}

/// Status and body of a request.
fn get(url: &str, token: Option<&str>) -> (u16, String) {
    let mut request = agent().get(url);
    if let Some(token) = token {
        request = request.header("Authorization", &format!("Bearer {token}"));
    }
    let mut response = request.call().expect("harbour answers");
    let status = response.status().as_u16();
    (
        status,
        response.body_mut().read_to_string().unwrap_or_default(),
    )
}

fn post(url: &str, token: Option<&str>, body: &str) -> (u16, String) {
    let mut request = agent().post(url);
    if let Some(token) = token {
        request = request.header("Authorization", &format!("Bearer {token}"));
    }
    let mut response = request.send(body).expect("harbour answers");
    let status = response.status().as_u16();
    (
        status,
        response.body_mut().read_to_string().unwrap_or_default(),
    )
}

fn json(text: &str) -> Value {
    serde_json::from_str(text).expect("JSON")
}

/// Waits up to 10 seconds, long even for a busy machine, until `done`.
fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(std::time::Instant::now() < deadline, "never: {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

fn quick() -> Timing {
    Timing {
        answer: Duration::from_secs(5),
        dock: Duration::from_millis(300),
        ..Timing::default()
    }
}

#[test]
fn serves_the_page_and_the_titles_of_the_displays_entered() {
    let (base, _) = start(quick());
    let (status, page) = get(&format!("{base}/d/hall"), None);
    assert_eq!(status, 200);
    assert!(page.contains("RTCPeerConnection"));
    // What the games say of themselves (ADR 35): the message, the icons by
    // gangway's name for them, the instructions on the controller.
    for part in [
        "message.about",
        "const ICON = \"icon:\"",
        "id=\"help\"",
        "id=\"rules\"",
        // Games players bring (ADR 40): the request, where they load, the
        // games played that are not on offer, where each comes from.
        "ask({ bring: reference })",
        "status.bringing",
        "status.own",
        "status.others",
        "g.source",
        // A game's version, and its changelog asked for when wanted
        // (ADR 35).
        "d.version",
        "tell({ changelog: g.id })",
        "message.changelog",
    ] {
        assert!(page.contains(part), "{part}");
    }
    // The controller has harbour's fonts, from harbour itself.
    for font in [
        "/static/fonts/jersey-10-latin-400-normal.woff2",
        "/static/fonts/Hack-Regular.woff2",
        "/static/fonts/Hack-Bold.woff2",
    ] {
        assert!(page.contains(font), "{font}");
        assert_eq!(get(&format!("{base}{font}"), None).0, 200, "{font}");
    }
    assert_eq!(get(&format!("{base}/d/foyer"), None).0, 200);
    assert_eq!(get(&format!("{base}/d/cellar"), None).0, 404);
    assert_eq!(get(&format!("{base}/d/Hall"), None).0, 404);
    let (status, index) = get(&format!("{base}/"), None);
    assert_eq!(status, 200);
    let hall = index
        .find("<a href=\"/d/hall\">Hall</a>")
        .expect("hall listed");
    let foyer = index
        .find("<a href=\"/d/foyer\">Foyer</a>")
        .expect("foyer listed");
    assert!(hall < foyer, "oldest first: {index}");
    let (status, info) = get(&format!("{base}/api/display/foyer"), None);
    assert_eq!(status, 200);
    assert_eq!(
        json(&info),
        json!({ "name": "foyer", "title": "Foyer", "description": "" })
    );
    assert_eq!(get(&format!("{base}/api/display/cellar"), None).0, 404);
    assert_eq!(get(&format!("{base}/nothing"), None).0, 404);
}

#[test]
fn passes_offer_and_answer() {
    let (base, session) = start(quick());
    let phone = {
        let base = base.clone();
        thread::spawn(move || {
            post(
                &format!("{base}/api/offer/foyer"),
                None,
                r#"{"sdp":"offer"}"#,
            )
        })
    };
    // Gangway polls until the offer is there.
    let offer = loop {
        let (status, body) = get(&format!("{base}{DOCK}"), Some(&session));
        if status == 200 {
            break json(&body);
        }
        assert_eq!(status, 204);
    };
    assert_eq!(offer["sdp"], "offer");
    assert_eq!(offer["display"], "foyer");
    let id = offer["id"].as_str().expect("an id");
    let (status, _) = post(
        &format!("{base}/api/answer/{id}"),
        Some(&session),
        r#"{"sdp":"answer"}"#,
    );
    assert_eq!(status, 200);
    let (status, body) = phone.join().unwrap();
    assert_eq!(status, 200);
    assert_eq!(json(&body), json!({ "sdp": "answer" }));
    // An answer counts once.
    let (status, _) = post(
        &format!("{base}/api/answer/{id}"),
        Some(&session),
        r#"{"sdp":"again"}"#,
    );
    assert_eq!(status, 404);
}

#[test]
fn gangway_needs_its_captains_session() {
    let (base, session) = start(quick());
    assert_eq!(get(&format!("{base}{DOCK}"), None).0, 403);
    assert_eq!(get(&format!("{base}{DOCK}"), Some(&"0".repeat(64))).0, 403);
    assert_eq!(get(&format!("{base}{DOCK}"), Some("short")).0, 403);
    assert_eq!(
        post(&format!("{base}/api/answer/1"), None, r#"{"sdp":"x"}"#).0,
        403
    );
    assert_eq!(get(&format!("{base}{DOCK}"), Some(&session)).0, 204);
}

#[test]
fn a_captain_logs_in_only_with_its_key_signing_a_fresh_challenge_for_this_harbour() {
    let server = TcpListener::bind("127.0.0.1:0").expect("a free port");
    let base = format!("http://{}", server.local_addr().unwrap());
    let db = Database::in_memory().unwrap();
    installations::add(&db, "hall").unwrap();
    let captain = Captain::new();
    installations::register(&db, "hall", &captain.public()).unwrap();
    let harbour = Harbour::new(
        Settings {
            forwarded: false,
            timing: quick(),
            limits: Limits::default(),
            github: harbour::GITHUB.into(),
        },
        db,
    )
    .unwrap();
    thread::spawn(move || harbour::serve(server, &Arc::clone(&harbour)));
    let host = base.trim_start_matches("http://").to_string();
    // A key no installation has, or a signature for another harbour.
    assert_eq!(Captain::new().try_log_in_as(&base, &host).0, 403);
    assert_eq!(captain.try_log_in_as(&base, "harbour.example.org").0, 403);
    let (status, body) = captain.try_log_in_as(&base, &host);
    assert_eq!(status, 200, "{body}");
    let session = json(&body)["session"].as_str().unwrap().to_string();
    assert_eq!(get(&format!("{base}{DOCK}"), Some(&session)).0, 204);
    // A challenge counts once, and only as harbour made it.
    let challenge = json(&post(&format!("{base}/api/challenge"), None, "").1)["challenge"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(challenge.len(), 128);
    let login = |challenge: &str, signature: &str| {
        let body =
            json!({ "key": captain.written(), "challenge": challenge, "signature": signature });
        post(&format!("{base}/api/login"), None, &body.to_string()).0
    };
    assert_eq!(login(&challenge, &"00".repeat(64)), 403);
    assert_eq!(login("zz", "00"), 400);
    assert_eq!(post(&format!("{base}/api/login"), None, "{}").0, 400);
    // Logged in twice: two sessions.
    let other = captain.log_in(&base);
    assert_ne!(other, session);
    assert_eq!(get(&format!("{base}{DOCK}"), Some(&other)).0, 204);
}

#[test]
fn a_new_key_ends_the_old_ones_sessions() {
    let path = std::env::temp_dir().join(format!("harbour-key-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let db = Database::open(&path).unwrap();
    installations::add(&db, "hall").unwrap();
    let old = Captain::new();
    installations::register(&db, "hall", &old.public()).unwrap();
    let server = TcpListener::bind("127.0.0.1:0").expect("a free port");
    let base = format!("http://{}", server.local_addr().unwrap());
    let harbour = Harbour::new(
        Settings {
            forwarded: false,
            timing: quick(),
            limits: Limits::default(),
            github: harbour::GITHUB.into(),
        },
        db,
    )
    .unwrap();
    thread::spawn(move || harbour::serve(server, &Arc::clone(&harbour)));
    let session = old.log_in(&base);
    assert_eq!(get(&format!("{base}{DOCK}"), Some(&session)).0, 204);
    // Registered on the command line, by another process.
    let new = Captain::new();
    installations::register(&Database::open(&path).unwrap(), "hall", &new.public()).unwrap();
    assert_eq!(get(&format!("{base}{DOCK}"), Some(&session)).0, 403);
    assert_eq!(old.try_log_in_as(&base, &base[7..]).0, 403);
    let session = new.log_in(&base);
    assert_eq!(get(&format!("{base}{DOCK}"), Some(&session)).0, 204);
    std::fs::remove_file(&path).unwrap();
}

/// gangway's request for offers: its status and the version of the
/// displays it says.
fn dock_version(base: &str, session: &str) -> (u16, String) {
    dock_versions(base, session, "").0
}

/// The same, with `query`, and the version of the games too.
fn dock_versions(base: &str, session: &str, query: &str) -> ((u16, String), String) {
    let response = agent()
        .get(format!("{base}{DOCK}{query}"))
        .header("Authorization", &format!("Bearer {session}"))
        .call()
        .expect("harbour answers");
    let version = response
        .headers()
        .get(harbour::DISPLAYS_VERSION)
        .map(|v| v.to_str().expect("ASCII").to_string())
        .unwrap_or_default();
    let games = response
        .headers()
        .get(harbour::GAMES_VERSION)
        .map(|v| v.to_str().expect("ASCII").to_string())
        .unwrap_or_default();
    ((response.status().as_u16(), version), games)
}

#[test]
fn the_captain_fetches_its_games_when_their_version_changes() {
    // The dock waits longer than the change takes to come, also on a slow
    // machine, so that only the change can end the wait early.
    let timing = Timing {
        dock: Duration::from_secs(2),
        ..quick()
    };
    let (base, session, harbour) = start_harbour(timing);
    let (status, body) = get(&format!("{base}/api/games"), Some(&session));
    assert_eq!(status, 200);
    let listing = json(&body);
    assert_eq!(listing["games"], json!([]));
    let old = listing["version"].as_str().unwrap().to_string();
    let ((status, _), version) = dock_versions(&base, &session, "");
    assert_eq!((status, version.as_str()), (204, old.as_str()));
    // A change ends the dock's wait at once, with the new version; made
    // once the request waits.
    let come = harbour.docks_come();
    let waiting = {
        let (base, session) = (base.clone(), session.clone());
        thread::spawn(move || {
            let started = std::time::Instant::now();
            (dock_versions(&base, &session, ""), started.elapsed())
        })
    };
    until("the dock waits", || harbour.docks_come() > come);
    let checked = harbour::games::Checked {
        reference: pixelgischt::loader::Reference::parse("anna/games/race").unwrap(),
        commit: "0123456789abcdef0123456789abcdef01234567".into(),
        name: "Race".into(),
        players: [2, 4],
        about: pixelgischt::quarters::About::default(),
    };
    let id = harbour.add_game(&checked, false).unwrap();
    let (((status, _), version), waited) = waiting.join().unwrap();
    assert_eq!(status, 204);
    assert!(waited < timing.dock, "{waited:?}");
    assert_ne!(version, old);
    let listing = json(&get(&format!("{base}/api/games"), Some(&session)).1);
    assert_eq!(listing["version"], version.as_str());
    assert_eq!(listing["games"][0]["id"], id);
    assert_eq!(
        listing["games"][0]["reference"],
        "anna/games/race@0123456789abcdef0123456789abcdef01234567"
    );
    // A dock that knows older games does not wait at all; one that knows
    // these waits its time.
    let started = std::time::Instant::now();
    let ((status, _), now) = dock_versions(&base, &session, &format!("?games={old}"));
    assert_eq!((status, now.as_str()), (204, version.as_str()));
    assert!(
        started.elapsed() < timing.dock / 2,
        "{:?}",
        started.elapsed()
    );
    let started = std::time::Instant::now();
    let ((status, _), _) = dock_versions(&base, &session, &format!("?games={version}"));
    assert_eq!(status, 204);
    assert!(started.elapsed() >= timing.dock, "{:?}", started.elapsed());
}

#[test]
fn the_captain_fetches_its_displays_when_their_version_changes() {
    let server = TcpListener::bind("127.0.0.1:0").expect("a free port");
    let base = format!("http://{}", server.local_addr().unwrap());
    let captain = Captain::new();
    let harbour = Harbour::single(
        Settings {
            forwarded: false,
            timing: Timing {
                answer: Duration::from_secs(5),
                dock: Duration::from_secs(5),
                ..Timing::default()
            },
            limits: Limits::default(),
            github: harbour::GITHUB.into(),
        },
        &captain.public(),
    );
    {
        let harbour = Arc::clone(&harbour);
        thread::spawn(move || harbour::serve(server, &harbour));
    }
    let session = captain.log_in(&base);
    assert_eq!(get(&format!("{base}/api/displays"), None).0, 403);
    let (status, body) = get(&format!("{base}/api/displays"), Some(&session));
    assert_eq!(status, 200);
    let listing = json(&body);
    assert_eq!(
        listing["displays"],
        json!([
            { "name": "hall", "address": "10.0.0.5:1337", "title": "Hall", "description": "" },
            { "name": "foyer", "address": "10.0.0.6:1337", "title": "Foyer", "description": "" },
        ])
    );
    // A change ends the dock's wait at once, with the new version; made
    // once the request waits.
    let come = harbour.docks_come();
    let waiting = {
        let (base, session) = (base.clone(), session.clone());
        thread::spawn(move || {
            let started = std::time::Instant::now();
            (dock_version(&base, &session), started.elapsed())
        })
    };
    until("the dock waits", || harbour.docks_come() > come);
    let fields = Fields {
        name: "cellar".into(),
        address: "[fd00::7]:1337".into(),
        title: "Keller".into(),
        description: "Unten links.\nDie Treppe runter.".into(),
    };
    harbour.add_display("main", &fields).unwrap();
    let ((status, version), waited) = waiting.join().unwrap();
    assert_eq!(status, 204);
    // Well before its 5 seconds were up.
    assert!(waited < Duration::from_secs(4), "{waited:?}");
    let old = listing["version"].as_str().unwrap().to_string();
    assert_ne!(version, old);
    // A dock that knows an older list does not wait at all.
    let started = std::time::Instant::now();
    let stale = agent()
        .get(format!("{base}{DOCK}?displays={old}"))
        .header("Authorization", &format!("Bearer {session}"))
        .call()
        .unwrap();
    assert_eq!(stale.status().as_u16(), 204);
    assert!(started.elapsed() < Duration::from_secs(4));
    assert_eq!(
        stale.headers()[harbour::DISPLAYS_VERSION].to_str().unwrap(),
        version
    );
    let listing = json(&get(&format!("{base}/api/displays"), Some(&session)).1);
    assert_eq!(listing["version"], version.as_str());
    assert_eq!(listing["displays"][2]["name"], "cellar");
    assert_eq!(get(&format!("{base}/d/cellar"), None).0, 200);
    // Only this installation's: another's do not count.
    assert!(matches!(
        harbour.add_display("cellar", &fields),
        Err(displays::DisplayError::NoInstallation(_))
    ));
}

#[test]
fn the_dock_waits_and_comes_back_empty() {
    let (base, session) = start(quick());
    assert_eq!(get(&format!("{base}{DOCK}"), Some(&session)).0, 204);
}

#[test]
fn a_phone_gives_up_and_a_late_answer_is_refused() {
    let (base, session) = start(Timing {
        answer: Duration::from_millis(300),
        dock: Duration::from_millis(300),
        ..Timing::default()
    });
    let (status, _) = post(
        &format!("{base}/api/offer/hall"),
        None,
        r#"{"sdp":"offer"}"#,
    );
    assert_eq!(status, 504);
    // The offer it left is gone as well.
    assert_eq!(get(&format!("{base}{DOCK}"), Some(&session)).0, 204);
    let (status, _) = post(
        &format!("{base}/api/answer/0000000000000000"),
        Some(&session),
        r#"{"sdp":"late"}"#,
    );
    assert_eq!(status, 404);
}

#[test]
fn bad_offers_are_turned_away() {
    let (base, session) = start(quick());
    let url = format!("{base}/api/offer/hall");
    assert_eq!(post(&url, None, "not json").0, 400);
    assert_eq!(post(&url, None, r#"{"other":1}"#).0, 400);
    let large = format!(r#"{{"sdp":"{}"}}"#, "x".repeat(MAX_BODY));
    assert_eq!(post(&url, None, &large).0, 413);
    assert_eq!(
        post(&format!("{base}/api/offer/Hall"), None, r#"{"sdp":"x"}"#).0,
        404
    );
    // Once gangway has named its displays, others are turned away.
    assert_eq!(get(&format!("{base}{DOCK}"), Some(&session)).0, 204);
    assert_eq!(
        post(&format!("{base}/api/offer/cellar"), None, r#"{"sdp":"x"}"#).0,
        404
    );
}

#[test]
fn too_many_waiting_phones_are_turned_away() {
    // Few, so they are queued quickly.
    let limits = Limits {
        pending: 3,
        ..Limits::default()
    };
    let (base, session, harbour) = start_harbour_with(
        Timing {
            answer: Duration::from_secs(20),
            dock: Duration::from_millis(300),
            ..Timing::default()
        },
        limits,
        false,
    );
    let pending = limits.pending;
    let phones: Vec<_> = (0..pending)
        .map(|_| {
            let base = base.clone();
            thread::spawn(move || post(&format!("{base}/api/offer/hall"), None, r#"{"sdp":"x"}"#))
        })
        .collect();
    // Once all of them are queued, one more is refused at once.
    until("all queued", || harbour.offers_waiting() == pending);
    assert_eq!(
        post(&format!("{base}/api/offer/foyer"), None, r#"{"sdp":"x"}"#).0,
        503
    );
    // Gangway answers them all.
    for _ in 0..pending {
        let (status, body) = get(&format!("{base}{DOCK}"), Some(&session));
        assert_eq!(status, 200);
        let id = json(&body)["id"].as_str().expect("an id").to_string();
        let answered = post(
            &format!("{base}/api/answer/{id}"),
            Some(&session),
            r#"{"sdp":"y"}"#,
        );
        assert_eq!(answered.0, 200);
    }
    for phone in phones {
        assert_eq!(phone.join().unwrap().0, 200);
    }
}

#[test]
fn a_new_dock_request_takes_over_from_an_old_one() {
    let dock = Duration::from_secs(5);
    let (base, session, harbour) = start_harbour(Timing {
        answer: Duration::from_secs(10),
        dock,
        ..Timing::default()
    });
    // A gangway that went away left its request waiting.
    let started = std::time::Instant::now();
    let old = {
        let (base, session) = (base.clone(), session.clone());
        thread::spawn(move || {
            let reply = get(&format!("{base}{DOCK}"), Some(&session));
            (reply, started.elapsed())
        })
    };
    until("the old request waits", || harbour.docks_come() == 1);
    let new = {
        let (base, session) = (base.clone(), session.clone());
        thread::spawn(move || get(&format!("{base}{DOCK}"), Some(&session)))
    };
    // The old request gives up as soon as the new one comes, long before
    // its time is up, so it cannot take the next offer.
    let ((status, _), took) = old.join().unwrap();
    assert_eq!(status, 204);
    assert!(took < dock, "the old request waited {took:?}");
    let phone = {
        let base = base.clone();
        thread::spawn(move || {
            post(
                &format!("{base}/api/offer/hall"),
                None,
                r#"{"sdp":"offer"}"#,
            )
        })
    };
    let (status, body) = new.join().unwrap();
    assert_eq!(status, 200);
    let id = json(&body)["id"].as_str().expect("an id").to_string();
    post(
        &format!("{base}/api/answer/{id}"),
        Some(&session),
        r#"{"sdp":"answer"}"#,
    );
    assert_eq!(phone.join().unwrap().0, 200);
}

/// Posts an offer as coming from `address` through a proxy.
fn offer_from(base: &str, address: &str) -> u16 {
    let mut response = agent()
        .post(&format!("{base}/api/offer/hall"))
        .header("X-Forwarded-For", &format!("203.0.113.9, {address}"))
        .send(r#"{"sdp":"x"}"#)
        .expect("harbour answers");
    let _ = response.body_mut().read_to_string();
    response.status().as_u16()
}

#[test]
fn too_many_offers_from_one_address_are_turned_away() {
    let limits = Limits {
        offers: 2,
        ..Limits::default()
    };
    let timing = Timing {
        answer: Duration::from_millis(100),
        dock: Duration::from_millis(100),
        ..Timing::default()
    };
    let (base, _) = start_with(timing, limits, false);
    let url = format!("{base}/api/offer/hall");
    assert_eq!(post(&url, None, r#"{"sdp":"x"}"#).0, 504);
    assert_eq!(post(&url, None, r#"{"sdp":"x"}"#).0, 504);
    assert_eq!(post(&url, None, r#"{"sdp":"x"}"#).0, 429);
}

#[test]
fn behind_a_proxy_the_forwarded_address_counts() {
    let limits = Limits {
        offers: 1,
        ..Limits::default()
    };
    let timing = Timing {
        answer: Duration::from_millis(100),
        dock: Duration::from_millis(100),
        ..Timing::default()
    };
    let (base, _) = start_with(timing, limits, true);
    assert_eq!(offer_from(&base, "198.51.100.1"), 504);
    assert_eq!(offer_from(&base, "198.51.100.1"), 429);
    // Another phone behind the same proxy.
    assert_eq!(offer_from(&base, "198.51.100.2"), 504);
    // Without the header there is no address to count.
    assert_eq!(
        post(&format!("{base}/api/offer/hall"), None, r#"{"sdp":"x"}"#).0,
        400
    );
}

#[test]
fn without_a_proxy_the_forwarded_address_is_ignored() {
    let limits = Limits {
        offers: 1,
        ..Limits::default()
    };
    let timing = Timing {
        answer: Duration::from_millis(100),
        dock: Duration::from_millis(100),
        ..Timing::default()
    };
    let (base, _) = start_with(timing, limits, false);
    assert_eq!(offer_from(&base, "198.51.100.1"), 504);
    // A made-up header does not get around the limit.
    assert_eq!(offer_from(&base, "198.51.100.2"), 429);
}

#[test]
fn too_many_requests_at_once_are_turned_away() {
    let limits = Limits {
        requests: 2,
        ..Limits::default()
    };
    // The phones wait long enough for the checks below, also on a busy
    // machine.
    let timing = Timing {
        answer: Duration::from_secs(5),
        dock: Duration::from_secs(2),
        ..Timing::default()
    };
    let (base, session, harbour) = start_harbour_with(timing, limits, false);
    // Two phones wait for their answers.
    let waiting: Vec<_> = (0..2)
        .map(|_| {
            let base = base.clone();
            thread::spawn(move || post(&format!("{base}/api/offer/hall"), None, r#"{"sdp":"x"}"#))
        })
        .collect();
    until("both phones wait", || harbour.offers_waiting() == 2);
    assert_eq!(get(&format!("{base}/d/hall"), None).0, 503);
    // Gangway is turned away too; the phones give up in time.
    assert_eq!(get(&format!("{base}{DOCK}"), Some(&session)).0, 503);
    for request in waiting {
        assert_eq!(request.join().unwrap().0, 504);
    }
    // Once they are done, harbour takes requests again.
    assert_eq!(get(&format!("{base}/d/hall"), None).0, 200);
}

#[test]
fn gangway_posts_the_sailors_statistics_for_everyone_to_see() {
    let (base, session) = start(quick());
    let url = format!("{base}/api/stats");
    // Nothing yet.
    assert_eq!(get(&url, None), (200, "null".to_string()));
    let (status, page) = get(&format!("{base}/stats"), None);
    assert_eq!(status, 200);
    assert!(page.contains("No news from the captain yet."));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let stats = json!({
        "sailing": "0123456789abcdef",
        "version": "0.1.0",
        "display": "hall",
        "game": "Pixel Pirates",
        "sailors": [{
            "name": "anna",
            "gang": "galley",
            "protocol": 1,
            "software": "0.1.0",
            "since": 1_765_000_000u64,
            "pixels_per_second": 1200,
            "bytes_per_second": 24000,
            "sprites": 3
        }],
        "totals": [{
            "display": "hall",
            "name": "anna",
            "gang": "galley",
            "pixels": 5_000_000u64,
            "bytes": 100_000_000u64,
            "sessions": 1,
            "first": 1_764_000_000u64,
            "last": 1_765_000_000u64
        }],
        "numbers": {"scene": 12000, "rate": 1200, "reach": null, "sounded": null, "sailors": 2, "pixels": 2073600},
        "refused": [{"name": "bo", "protocol": 2, "software": "0.2.0", "too": "new", "at": 1_765_000_000u64}],
        "voyages": [{"n": 1, "game": "pirates", "name": "Pixel Pirates", "source": null, "display": "hall",
            "started": now - 100, "ended": null, "ending": null, "most": 2, "players": 2}],
        "soundings": [{"n": 1, "at": now - 10, "display": "hall", "threshold": 0.35,
            "steps": [{"pixels": 256, "share": 0.9}], "reach": {"less": 256}, "pixels": 2_073_600u64,
            "rate": 40_000, "sailors": 2}]
    });
    // Only gangway may post them.
    assert_eq!(post(&url, None, &stats.to_string()).0, 403);
    assert_eq!(post(&url, Some("wrong"), &stats.to_string()).0, 403);
    // No history before any captain reported.
    let history = format!("{base}/api/stats/history");
    assert_eq!(get(&history, None), (200, "null".to_string()));
    assert!(!get(&format!("{base}/stats"), None).1.contains("Over time"));
    assert_eq!(post(&url, Some(&session), &stats.to_string()).0, 200);
    // Everyone may see them.
    let (status, body) = get(&url, None);
    assert_eq!(status, 200);
    let shown = json(&body);
    // Seconds since it came: none to speak of, a few on a busy machine.
    assert!(shown["age"].as_u64().unwrap() < 10, "{shown}");
    assert_eq!(shown["game"], "Pixel Pirates");
    assert_eq!(shown["totals"][0]["pixels"], 5_000_000);
    assert_eq!(shown["totals"][0]["gang"], "galley");
    let (_, page) = get(&format!("{base}/stats"), None);
    assert!(page.contains("Pixel Pirates") && page.contains("<header>anna</header>"));
    assert_eq!(shown["numbers"]["scene"], 12000);
    assert!(page.contains("<dt>Scene</dt><dd>12.0 k px</dd>"), "{page}");
    assert!(page.contains("<dt>Crew</dt><dd>1.2 k px/s, 2 sailors</dd>"));
    // With the sailors' versions, and those refused for theirs (ADR 39).
    assert!(
        page.contains("<dt>Version</dt><dd>0.1.0, protocol 1</dd>"),
        "{page}"
    );
    assert!(page.contains("<header>bo</header>") && page.contains("0.2.0, protocol 2"));
    assert_eq!(shown["refused"][0]["too"], "new");
    assert!(get(&format!("{base}/"), None).1.contains("/stats"));
    // And over time (ADR 43): the page, the JSON and the minutes as CSV.
    assert!(page.contains("<h2>Over time</h2>"), "{page}");
    assert!(
        page.contains("<li>anna <small>of galley</small>: 5.00 M</li>"),
        "{page}"
    );
    assert!(page.contains("<header>Pixel Pirates</header>"), "{page}");
    let (status, body) = get(&history, None);
    assert_eq!(status, 200);
    let over = json(&body);
    assert_eq!(
        (over["over"].as_str(), over["bucket"].as_u64()),
        (Some("hour"), Some(60))
    );
    assert_eq!(over["sent"][0]["pixels"], 5_000_000);
    assert_eq!(over["all"]["gangs"][0]["gang"], "galley");
    assert_eq!(over["soundings"][0]["reach"]["less"], 256);
    assert_eq!(over["voyages"][0]["name"], "Pixel Pirates");
    let day = json(&get(&format!("{history}?over=day"), None).1);
    assert_eq!(day["bucket"], 900);
    assert!(
        get(&format!("{base}/stats?over=day"), None)
            .1
            .contains("<strong>The last day</strong>")
    );
    assert_eq!(get(&format!("{history}?over=year"), None).0, 400);
    let csv = format!("{base}/api/stats/minutes.csv");
    let (status, body) = get(&csv, None);
    assert_eq!(status, 200);
    let lines: Vec<&str> = body.lines().collect();
    assert_eq!(lines[0], "minute,display,sailor,gang,pixels,bytes,sessions");
    assert!(
        lines[1].ends_with(",hall,anna,galley,5000000,100000000,1"),
        "{body}"
    );
    assert_eq!(
        get(&format!("{csv}?from=0&to=60"), None).1.lines().count(),
        1
    );
    assert_eq!(get(&format!("{csv}?from=60&to=0"), None).0, 400);
    assert_eq!(get(&format!("{csv}?from=0&to={}", 8 * 86_400), None).0, 400);
    // What does not fit is turned away, and the last good ones stay.
    let mut bad = stats.clone();
    bad["sailors"][0]["name"] = json!("<script>");
    assert_eq!(post(&url, Some(&session), &bad.to_string()).0, 400);
    let mut bad = stats.clone();
    bad["sailors"][0]["software"] = json!("<b>0.1</b> x");
    assert_eq!(post(&url, Some(&session), &bad.to_string()).0, 400);
    let mut bad = stats.clone();
    bad["totals"][0]["gang"] = json!("<b>");
    assert_eq!(post(&url, Some(&session), &bad.to_string()).0, 400);
    let mut bad = stats.clone();
    bad["sailing"] = json!("captain");
    assert_eq!(post(&url, Some(&session), &bad.to_string()).0, 400);
    assert_eq!(post(&url, Some(&session), "{}").0, 400);
    assert_eq!(json(&get(&url, None).1)["sailors"][0]["name"], "anna");
}

/// harbour with two installations, hall and foyer; their captains'
/// sessions.
fn start_two() -> (String, String, String, Arc<Harbour>) {
    let server = TcpListener::bind("127.0.0.1:0").expect("a free port");
    let addr = server.local_addr().expect("an address");
    let db = Database::in_memory().expect("SQLite in memory");
    let (hall, foyer) = (Captain::new(), Captain::new());
    for (name, captain, display) in [("hall", &hall, "a"), ("foyer", &foyer, "b")] {
        installations::add(&db, name).expect("an installation");
        installations::register(&db, name, &captain.public()).expect("its key");
        let fields = Fields {
            name: display.into(),
            address: "10.0.0.5:1337".into(),
            title: display.to_uppercase(),
            description: String::new(),
        };
        displays::add(&db, name, &fields).expect("its display");
    }
    let harbour = Harbour::new(
        Settings {
            forwarded: false,
            timing: quick(),
            limits: Limits::default(),
            github: harbour::GITHUB.into(),
        },
        db,
    )
    .expect("harbour on a new database");
    {
        let harbour = Arc::clone(&harbour);
        thread::spawn(move || harbour::serve(server, &harbour));
    }
    let base = format!("http://{addr}");
    let (hall, foyer) = (hall.log_in(&base), foyer.log_in(&base));
    (base, hall, foyer, harbour)
}

#[test]
fn each_installation_gets_the_phones_of_its_own_displays() {
    let (base, hall, foyer, harbour) = start_two();
    // Each gets the list of its own.
    let names = |session: &str| {
        let listing = json(&get(&format!("{base}/api/displays"), Some(session)).1);
        listing["displays"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["name"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&hall), ["a"]);
    assert_eq!(names(&foyer), ["b"]);
    assert_eq!(get(&format!("{base}/d/a"), None).0, 200);
    assert_eq!(get(&format!("{base}/d/b"), None).0, 200);
    assert_eq!(get(&format!("{base}/d/c"), None).0, 404);
    // A phone at display b: only foyer gets its offer, and only foyer may
    // answer it.
    let phone = {
        let base = base.clone();
        thread::spawn(move || post(&format!("{base}/api/offer/b"), None, r#"{"sdp":"offer"}"#))
    };
    until("the offer waits", || harbour.offers_waiting() == 1);
    assert_eq!(get(&format!("{base}/api/dock"), Some(&hall)).0, 204);
    let (status, body) = get(&format!("{base}/api/dock"), Some(&foyer));
    assert_eq!(status, 200);
    let offer = json(&body);
    assert_eq!(offer["display"], "b");
    let id = offer["id"].as_str().unwrap();
    let answer = |token: &str| {
        post(
            &format!("{base}/api/answer/{id}"),
            Some(token),
            r#"{"sdp":"answer"}"#,
        )
        .0
    };
    assert_eq!(answer(&hall), 404);
    assert_eq!(answer(&foyer), 200);
    assert_eq!(phone.join().unwrap().0, 200);
    // A session harbour did not give is turned away.
    assert_eq!(
        get(&format!("{base}/api/dock"), Some(&"0".repeat(64))).0,
        403
    );
    assert_eq!(get(&format!("{base}/api/dock"), None).0, 403);
}

#[test]
fn the_displays_last_after_a_restart() {
    let path = std::env::temp_dir().join(format!("harbour-serve-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let captain = Captain::new();
    {
        let db = Database::open(&path).unwrap();
        installations::add(&db, "hall").unwrap();
        installations::register(&db, "hall", &captain.public()).unwrap();
        let fields = Fields {
            name: "a".into(),
            address: "10.0.0.5:1337".into(),
            title: "A".into(),
            description: String::new(),
        };
        displays::add(&db, "hall", &fields).unwrap();
    }
    let server = TcpListener::bind("127.0.0.1:0").expect("a free port");
    let addr = server.local_addr().expect("an address");
    let harbour = Harbour::new(
        Settings {
            forwarded: false,
            timing: quick(),
            limits: Limits::default(),
            github: harbour::GITHUB.into(),
        },
        Database::open(&path).unwrap(),
    )
    .unwrap();
    thread::spawn(move || harbour::serve(server, &Arc::clone(&harbour)));
    let base = format!("http://{addr}");
    // Known before the captain logs in again.
    assert_eq!(get(&format!("{base}/d/a"), None).0, 200);
    assert_eq!(get(&format!("{base}/d/b"), None).0, 404);
    let session = captain.log_in(&base);
    assert_eq!(get(&format!("{base}/api/dock"), Some(&session)).0, 204);
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn sailors_ask_where_their_captain_is() {
    let server = TcpListener::bind("127.0.0.1:0").expect("a free port");
    let base = format!("http://{}", server.local_addr().unwrap());
    let db = Database::in_memory().unwrap();
    let captain = Captain::new();
    installations::add(&db, "hall").unwrap();
    installations::register(&db, "hall", &captain.public()).unwrap();
    installations::add(&db, "cellar").unwrap();
    let harbour = Harbour::new(
        Settings {
            forwarded: false,
            timing: quick(),
            limits: Limits::default(),
            github: harbour::GITHUB.into(),
        },
        db,
    )
    .unwrap();
    thread::spawn(move || harbour::serve(server, &Arc::clone(&harbour)));
    let crew = format!("{base}/api/crew/hall");
    let pin = write_pin(&pin(&captain.public()));
    // The pin before the captain said where it is.
    let (status, body) = get(&crew, None);
    assert_eq!(status, 200);
    assert_eq!(json(&body), json!({ "address": null, "pin": pin }));
    // Only the captain says where, with its session.
    let announce = format!("{base}/api/crew");
    assert_eq!(
        post(&announce, None, r#"{"address":"10.0.0.9:1339"}"#).0,
        403
    );
    let session = captain.log_in(&base);
    for bad in [
        r#"{"address":"10.0.0.9"}"#,
        r#"{"address":"[fe80::1]:1339"}"#,
        r#"{"address":"10.0.0.9:0"}"#,
        r#"{"place":"x"}"#,
    ] {
        assert_eq!(post(&announce, Some(&session), bad).0, 400, "{bad}");
    }
    for address in ["10.0.0.9:1339", "[fd00::9]:1339", "captain.lan:1339"] {
        let body = format!(r#"{{"address":"{address}"}}"#);
        assert_eq!(post(&announce, Some(&session), &body).0, 200);
        let (_, body) = get(&crew, None);
        assert_eq!(json(&body), json!({ "address": address, "pin": pin }));
    }
    // An installation without a key has no captain; none is no installation.
    assert_eq!(get(&format!("{base}/api/crew/cellar"), None).0, 404);
    assert_eq!(get(&format!("{base}/api/crew/attic"), None).0, 404);
}

/// Sends `head` on a new connection to the harbour at `base`, and no more:
/// the connection.
fn raw(base: &str, head: &str) -> std::net::TcpStream {
    use std::io::Write;
    let mut stream =
        std::net::TcpStream::connect(base.trim_start_matches("http://")).expect("harbour is there");
    stream.write_all(head.as_bytes()).expect("harbour reads");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("a timeout for reading");
    stream
}

#[test]
fn a_request_may_take_so_long_in_all() {
    let timing = Timing {
        answer: Duration::from_secs(5),
        dock: Duration::from_secs(5),
        request: Duration::from_millis(500),
        ..Timing::default()
    };
    let (base, session) = start_with(timing, Limits::default(), false);
    // A client that sends its body slowly, or not at all.
    let mut slow = raw(
        &base,
        "POST /api/offer/hall HTTP/1.1\r\nHost: harbour\r\nContent-Length: 20\r\n\r\n{\"sdp\":",
    );
    let mut answer = String::new();
    std::io::Read::read_to_string(&mut slow, &mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 408"), "{answer}");
    // A phone whose captain does not answer, and the captain's wait.
    assert_eq!(
        post(&format!("{base}/api/offer/hall"), None, r#"{"sdp":"x"}"#).0,
        408
    );
    assert_eq!(get(&format!("{base}{DOCK}"), Some(&session)).0, 408);
}

#[test]
fn a_phone_that_goes_takes_its_offer_along() {
    let (base, session, harbour) = start_harbour(quick());
    let body = r#"{"sdp":"gone"}"#;
    let phone = raw(
        &base,
        &format!(
            "POST /api/offer/hall HTTP/1.1\r\nHost: harbour\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ),
    );
    // The offer is queued; then the phone goes, and its offer with it.
    until("the offer queued", || harbour.offers_waiting() == 1);
    drop(phone);
    until("the offer gone", || harbour.offers_waiting() == 0);
    // The captain gets no offer.
    assert_eq!(get(&format!("{base}{DOCK}"), Some(&session)).0, 204);
}

#[test]
fn pages_come_with_their_styles_and_fonts_which_browsers_may_keep() {
    let (base, _) = start(quick());
    let (status, index) = get(&format!("{base}/"), None);
    assert_eq!(status, 200);
    let version = index
        .split("/static/harbour.css?v=")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("the page links harbour's styles with their version");
    assert!(
        index.contains("href=\"/static/pico-2.1.1.min.css\""),
        "{index}"
    );
    for path in [
        "/static/pico-2.1.1.min.css".to_string(),
        format!("/static/harbour.css?v={version}"),
    ] {
        let response = agent()
            .get(format!("{base}{path}"))
            .call()
            .expect("harbour answers");
        assert_eq!(response.status().as_u16(), 200, "{path}");
        let header = |name: &str| response.headers()[name].to_str().unwrap().to_string();
        assert_eq!(header("Content-Type"), "text/css; charset=utf-8");
        assert!(header("Cache-Control").contains("immutable"), "{path}");
    }
    // The fonts, too.
    for font in [
        "jersey-10-latin-400-normal.woff2",
        "Hack-Regular.woff2",
        "Hack-Bold.woff2",
    ] {
        let response = agent()
            .get(format!("{base}/static/fonts/{font}"))
            .call()
            .expect("harbour answers");
        assert_eq!(response.status().as_u16(), 200, "{font}");
        assert_eq!(response.headers()["Content-Type"], "font/woff2");
        assert!(
            response.headers()["Cache-Control"]
                .to_str()
                .unwrap()
                .contains("immutable")
        );
    }
    // Everything else is not to be kept.
    let page = agent()
        .get(format!("{base}/"))
        .call()
        .expect("harbour answers");
    assert_eq!(page.headers()["Cache-Control"], "no-store");
}

#[test]
fn a_sailing_stays_with_the_installation_that_reported_it_first() {
    let (base, hall, foyer, _harbour) = start_two();
    let url = format!("{base}/api/stats");
    let stats = json!({
        "sailing": "0123456789abcdef",
        "version": "0.1.0",
        "display": "a",
        "game": null,
        "sailors": [],
        "totals": [{
            "display": "a",
            "name": "anna",
            "gang": "",
            "pixels": 10,
            "bytes": 200,
            "sessions": 1,
            "first": 1,
            "last": 2
        }],
        "numbers": {"scene": 0, "rate": 0, "reach": null, "sounded": null, "sailors": 1, "pixels": 0},
        "refused": [],
        "voyages": [],
        "soundings": []
    })
    .to_string();
    assert_eq!(post(&url, Some(&hall), &stats).0, 200);
    assert_eq!(post(&url, Some(&hall), &stats).0, 200);
    // Another captain with the same sailing is not counted for it.
    assert_eq!(post(&url, Some(&foyer), &stats).0, 409);
}
