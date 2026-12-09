//! harbour over HTTP: a phone's offer reaches gangway with its display, the
//! answer comes back, and everything else is turned away.

mod common;

use std::sync::Arc;
use std::thread;
use std::time::Duration;

use common::Captain;
use harbour::db::Database;
use harbour::installations;
use harbour::{Harbour, Limits, MAX_BODY, Settings, Timing};
use serde_json::{Value, json};
use tiny_http::Server;
use ureq::Agent;

/// Gangway's request for offers, naming the displays hall and foyer.
const DOCK: &str = "/api/dock?display=hall&display=foyer";

fn start(timing: Timing) -> (String, String) {
    start_with(timing, Limits::default(), false)
}

/// harbour with one installation, and its captain's session.
fn start_with(timing: Timing, limits: Limits, forwarded: bool) -> (String, String) {
    let server = Server::http("127.0.0.1:0").expect("a free port");
    let addr = server.server_addr().to_ip().expect("an IP address");
    let captain = Captain::new();
    let harbour = Harbour::single(
        Settings {
            forwarded,
            timing,
            limits,
        },
        &captain.public(),
    );
    thread::spawn(move || harbour::serve(server, &Arc::clone(&harbour)));
    let base = format!("http://{addr}");
    let session = captain.log_in(&base);
    (base, session)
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

fn quick() -> Timing {
    Timing {
        answer: Duration::from_secs(5),
        dock: Duration::from_millis(300),
    }
}

#[test]
fn serves_the_page_for_the_displays_gangway_names() {
    let (base, session) = start(quick());
    // Before gangway has docked, any proper name.
    let (status, page) = get(&format!("{base}/d/hall"), None);
    assert_eq!(status, 200);
    assert!(page.contains("RTCPeerConnection"));
    assert_eq!(get(&format!("{base}/d/cellar"), None).0, 200);
    assert_eq!(get(&format!("{base}/d/Cellar"), None).0, 404);
    assert!(!get(&format!("{base}/"), None).1.contains("/d/"));
    // Then only those gangway named.
    assert_eq!(get(&format!("{base}{DOCK}"), Some(&session)).0, 204);
    assert_eq!(get(&format!("{base}/d/hall"), None).0, 200);
    assert_eq!(get(&format!("{base}/d/foyer"), None).0, 200);
    assert_eq!(get(&format!("{base}/d/cellar"), None).0, 404);
    let (status, index) = get(&format!("{base}/"), None);
    assert_eq!(status, 200);
    assert!(index.contains("/d/hall") && index.contains("/d/foyer"));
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
    // Without a session, the displays named do not count.
    assert_eq!(get(&format!("{base}/d/cellar"), None).0, 200);
    assert_eq!(get(&format!("{base}{DOCK}"), Some(&session)).0, 204);
}

#[test]
fn a_captain_logs_in_only_with_its_key_signing_a_fresh_challenge_for_this_harbour() {
    let server = Server::http("127.0.0.1:0").expect("a free port");
    let base = format!("http://{}", server.server_addr().to_ip().unwrap());
    let db = Database::in_memory().unwrap();
    installations::add(&db, "hall").unwrap();
    let captain = Captain::new();
    installations::register(&db, "hall", &captain.public()).unwrap();
    let harbour = Harbour::new(
        Settings {
            forwarded: false,
            timing: quick(),
            limits: Limits::default(),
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
    let server = Server::http("127.0.0.1:0").expect("a free port");
    let base = format!("http://{}", server.server_addr().to_ip().unwrap());
    let harbour = Harbour::new(
        Settings {
            forwarded: false,
            timing: quick(),
            limits: Limits::default(),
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

#[test]
fn gangway_names_proper_displays() {
    let (base, session) = start(quick());
    for query in ["", "?display=Hall", "?display=hall&x=1", "?display="] {
        assert_eq!(
            get(&format!("{base}/api/dock{query}"), Some(&session)).0,
            400,
            "{query:?}"
        );
    }
    assert_eq!(get(&format!("{base}/api/dock/hall"), Some(&session)).0, 404);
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
    let (base, session) = start_with(
        Timing {
            answer: Duration::from_secs(20),
            dock: Duration::from_millis(300),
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
    // Time for all of them to queue; one more is refused at once.
    thread::sleep(Duration::from_secs(1));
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
    let (base, session) = start(Timing {
        answer: Duration::from_secs(10),
        dock: Duration::from_secs(5),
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
    thread::sleep(Duration::from_millis(300));
    let new = {
        let (base, session) = (base.clone(), session.clone());
        thread::spawn(move || get(&format!("{base}{DOCK}"), Some(&session)))
    };
    // The old request gives up as soon as the new one comes, long before
    // its time is up, so it cannot take the next offer.
    let ((status, _), took) = old.join().unwrap();
    assert_eq!(status, 204);
    assert!(
        took < Duration::from_secs(2),
        "the old request waited {took:?}"
    );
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
    let timing = Timing {
        answer: Duration::from_secs(2),
        dock: Duration::from_secs(2),
    };
    let (base, session) = start_with(timing, limits, false);
    // Two phones wait for their answers.
    let waiting: Vec<_> = (0..2)
        .map(|_| {
            let base = base.clone();
            thread::spawn(move || post(&format!("{base}/api/offer/hall"), None, r#"{"sdp":"x"}"#))
        })
        .collect();
    thread::sleep(Duration::from_millis(500));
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
    let stats = json!({
        "display": "hall",
        "game": "Pixel Pirates",
        "sailors": [{
            "name": "anna",
            "since": 1_765_000_000u64,
            "pixels_per_second": 1200,
            "bytes_per_second": 24000,
            "sprites": 3
        }],
        "totals": [{
            "name": "anna",
            "pixels": 5_000_000u64,
            "bytes": 100_000_000u64,
            "first": 1_764_000_000u64,
            "last": 1_765_000_000u64
        }]
    });
    // Only gangway may post them.
    assert_eq!(post(&url, None, &stats.to_string()).0, 403);
    assert_eq!(post(&url, Some("wrong"), &stats.to_string()).0, 403);
    assert_eq!(post(&url, Some(&session), &stats.to_string()).0, 200);
    // Everyone may see them.
    let (status, body) = get(&url, None);
    assert_eq!(status, 200);
    let shown = json(&body);
    assert_eq!(shown["age"], 0);
    assert_eq!(shown["game"], "Pixel Pirates");
    assert_eq!(shown["totals"][0]["pixels"], 5_000_000);
    let (_, page) = get(&format!("{base}/stats"), None);
    assert!(page.contains("Pixel Pirates") && page.contains("<td>anna</td>"));
    assert!(get(&format!("{base}/"), None).1.contains("/stats"));
    // What does not fit is turned away, and the last good ones stay.
    let mut bad = stats.clone();
    bad["sailors"][0]["name"] = json!("<script>");
    assert_eq!(post(&url, Some(&session), &bad.to_string()).0, 400);
    assert_eq!(post(&url, Some(&session), "{}").0, 400);
    assert_eq!(json(&get(&url, None).1)["sailors"][0]["name"], "anna");
}

/// harbour with two installations, hall and foyer; their captains'
/// sessions.
fn start_two() -> (String, String, String) {
    let server = Server::http("127.0.0.1:0").expect("a free port");
    let addr = server.server_addr().to_ip().expect("an IP address");
    let db = Database::in_memory().expect("SQLite in memory");
    let (hall, foyer) = (Captain::new(), Captain::new());
    for (name, captain) in [("hall", &hall), ("foyer", &foyer)] {
        installations::add(&db, name).expect("an installation");
        installations::register(&db, name, &captain.public()).expect("its key");
    }
    let harbour = Harbour::new(
        Settings {
            forwarded: false,
            timing: quick(),
            limits: Limits::default(),
        },
        db,
    )
    .expect("harbour on a new database");
    thread::spawn(move || harbour::serve(server, &Arc::clone(&harbour)));
    let base = format!("http://{addr}");
    let (hall, foyer) = (hall.log_in(&base), foyer.log_in(&base));
    (base, hall, foyer)
}

#[test]
fn each_installation_gets_the_phones_of_its_own_displays() {
    let (base, hall, foyer) = start_two();
    // Each names its displays; a name the other has is refused.
    assert_eq!(
        get(&format!("{base}/api/dock?display=a"), Some(&hall)).0,
        204
    );
    assert_eq!(
        get(&format!("{base}/api/dock?display=b"), Some(&foyer)).0,
        204
    );
    let (status, body) = get(
        &format!("{base}/api/dock?display=b&display=a"),
        Some(&foyer),
    );
    assert_eq!(status, 409, "{body}");
    assert!(body.contains(r#"display \"a\" belongs"#), "{body}");
    assert_eq!(get(&format!("{base}/d/a"), None).0, 200);
    assert_eq!(get(&format!("{base}/d/b"), None).0, 200);
    assert_eq!(get(&format!("{base}/d/c"), None).0, 404);
    // A phone at display b: only foyer gets its offer, and only foyer may
    // answer it.
    let phone = {
        let base = base.clone();
        thread::spawn(move || post(&format!("{base}/api/offer/b"), None, r#"{"sdp":"offer"}"#))
    };
    thread::sleep(Duration::from_millis(100));
    assert_eq!(
        get(&format!("{base}/api/dock?display=a"), Some(&hall)).0,
        204
    );
    let (status, body) = get(&format!("{base}/api/dock?display=b"), Some(&foyer));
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
        get(&format!("{base}/api/dock?display=c"), Some(&"0".repeat(64))).0,
        403
    );
    assert_eq!(get(&format!("{base}/api/dock?display=c"), None).0, 403);
}

#[test]
fn the_displays_named_last_after_a_restart() {
    let path = std::env::temp_dir().join(format!("harbour-serve-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let captain = Captain::new();
    {
        let db = Database::open(&path).unwrap();
        let hall = installations::add(&db, "hall").unwrap();
        installations::register(&db, "hall", &captain.public()).unwrap();
        installations::name_displays(&db, hall, &["a".to_string()]).unwrap();
    }
    let server = Server::http("127.0.0.1:0").expect("a free port");
    let addr = server.server_addr().to_ip().expect("an IP address");
    let harbour = Harbour::new(
        Settings {
            forwarded: false,
            timing: quick(),
            limits: Limits::default(),
        },
        Database::open(&path).unwrap(),
    )
    .unwrap();
    thread::spawn(move || harbour::serve(server, &Arc::clone(&harbour)));
    let base = format!("http://{addr}");
    // Known before the gangway docks again.
    assert_eq!(get(&format!("{base}/d/a"), None).0, 200);
    assert_eq!(get(&format!("{base}/d/b"), None).0, 404);
    let session = captain.log_in(&base);
    assert_eq!(
        get(&format!("{base}/api/dock?display=a"), Some(&session)).0,
        204
    );
    std::fs::remove_file(&path).unwrap();
}
