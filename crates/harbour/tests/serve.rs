//! harbour over HTTP: a phone's offer reaches the gangway, the answer comes
//! back, and everything else is turned away.

use std::sync::Arc;
use std::thread;
use std::time::Duration;

use std::collections::BTreeMap;

use harbour::{Harbour, Limits, MAX_BODY, Settings, Timing};
use serde_json::{Value, json};
use tiny_http::Server;
use ureq::Agent;

const TOKEN: &str = "0123456789abcdef";

/// The other display's token.
const OTHER: &str = "fedcba9876543210";

fn start(timing: Timing) -> String {
    start_with(timing, Limits::default(), false)
}

/// harbour with displays `test` and `wall`.
fn start_with(timing: Timing, limits: Limits, forwarded: bool) -> String {
    let server = Server::http("127.0.0.1:0").expect("a free port");
    let addr = server.server_addr().to_ip().expect("an IP address");
    let displays = BTreeMap::from([
        ("test".to_string(), TOKEN.to_string()),
        ("wall".to_string(), OTHER.to_string()),
    ]);
    let harbour = Harbour::new(Settings {
        displays,
        forwarded,
        timing,
        limits,
    });
    thread::spawn(move || harbour::serve(server, &Arc::clone(&harbour)));
    format!("http://{addr}")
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
fn serves_the_page_for_its_display_only() {
    let base = start(quick());
    let (status, page) = get(&format!("{base}/d/test"), None);
    assert_eq!(status, 200);
    assert!(page.contains("RTCPeerConnection"));
    assert_eq!(get(&format!("{base}/d/wall"), None).0, 200);
    assert_eq!(get(&format!("{base}/d/other"), None).0, 404);
    let (status, index) = get(&format!("{base}/"), None);
    assert_eq!(status, 200);
    assert!(index.contains("/d/test") && index.contains("/d/wall"));
    assert_eq!(get(&format!("{base}/nothing"), None).0, 404);
}

#[test]
fn passes_offer_and_answer() {
    let base = start(quick());
    let phone = {
        let base = base.clone();
        thread::spawn(move || {
            post(
                &format!("{base}/api/offer/test"),
                None,
                r#"{"sdp":"offer"}"#,
            )
        })
    };
    // The gangway polls until the offer is there.
    let offer = loop {
        let (status, body) = get(&format!("{base}/api/dock/test"), Some(TOKEN));
        if status == 200 {
            break json(&body);
        }
        assert_eq!(status, 204);
    };
    assert_eq!(offer["sdp"], "offer");
    let id = offer["id"].as_str().expect("an id");
    let (status, _) = post(
        &format!("{base}/api/answer/test/{id}"),
        Some(TOKEN),
        r#"{"sdp":"answer"}"#,
    );
    assert_eq!(status, 200);
    let (status, body) = phone.join().unwrap();
    assert_eq!(status, 200);
    assert_eq!(json(&body), json!({ "sdp": "answer" }));
    // An answer counts once.
    let (status, _) = post(
        &format!("{base}/api/answer/test/{id}"),
        Some(TOKEN),
        r#"{"sdp":"again"}"#,
    );
    assert_eq!(status, 404);
}

#[test]
fn the_gangway_needs_its_token() {
    let base = start(quick());
    assert_eq!(get(&format!("{base}/api/dock/test"), None).0, 403);
    assert_eq!(
        // Another display's token is no good either.
        get(&format!("{base}/api/dock/test"), Some(OTHER)).0,
        403
    );
    assert_eq!(get(&format!("{base}/api/dock/test"), Some("short")).0, 403);
    assert_eq!(
        post(&format!("{base}/api/answer/test/1"), None, r#"{"sdp":"x"}"#).0,
        403
    );
    assert_eq!(get(&format!("{base}/api/dock/other"), Some(TOKEN)).0, 404);
}

#[test]
fn the_dock_waits_and_comes_back_empty() {
    let base = start(quick());
    assert_eq!(get(&format!("{base}/api/dock/test"), Some(TOKEN)).0, 204);
}

#[test]
fn a_phone_gives_up_and_a_late_answer_is_refused() {
    let base = start(Timing {
        answer: Duration::from_millis(300),
        dock: Duration::from_millis(300),
    });
    let (status, _) = post(
        &format!("{base}/api/offer/test"),
        None,
        r#"{"sdp":"offer"}"#,
    );
    assert_eq!(status, 504);
    // The offer it left is gone as well.
    assert_eq!(get(&format!("{base}/api/dock/test"), Some(TOKEN)).0, 204);
    let (status, _) = post(
        &format!("{base}/api/answer/test/0000000000000000"),
        Some(TOKEN),
        r#"{"sdp":"late"}"#,
    );
    assert_eq!(status, 404);
}

#[test]
fn bad_offers_are_turned_away() {
    let base = start(quick());
    let url = format!("{base}/api/offer/test");
    assert_eq!(post(&url, None, "not json").0, 400);
    assert_eq!(post(&url, None, r#"{"other":1}"#).0, 400);
    let large = format!(r#"{{"sdp":"{}"}}"#, "x".repeat(MAX_BODY));
    assert_eq!(post(&url, None, &large).0, 413);
    assert_eq!(
        post(&format!("{base}/api/offer/other"), None, r#"{"sdp":"x"}"#).0,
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
    let base = start_with(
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
            thread::spawn(move || post(&format!("{base}/api/offer/test"), None, r#"{"sdp":"x"}"#))
        })
        .collect();
    // Time for all of them to queue; one more is refused at once.
    thread::sleep(Duration::from_secs(1));
    assert_eq!(
        post(&format!("{base}/api/offer/test"), None, r#"{"sdp":"x"}"#).0,
        503
    );
    // The gangway answers them all.
    for _ in 0..pending {
        let (status, body) = get(&format!("{base}/api/dock/test"), Some(TOKEN));
        assert_eq!(status, 200);
        let id = json(&body)["id"].as_str().expect("an id").to_string();
        let answered = post(
            &format!("{base}/api/answer/test/{id}"),
            Some(TOKEN),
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
    let base = start(Timing {
        answer: Duration::from_secs(10),
        dock: Duration::from_secs(5),
    });
    // A gangway that went away left its request waiting.
    let started = std::time::Instant::now();
    let old = {
        let base = base.clone();
        thread::spawn(move || {
            let reply = get(&format!("{base}/api/dock/test"), Some(TOKEN));
            (reply, started.elapsed())
        })
    };
    thread::sleep(Duration::from_millis(300));
    let new = {
        let base = base.clone();
        thread::spawn(move || get(&format!("{base}/api/dock/test"), Some(TOKEN)))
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
                &format!("{base}/api/offer/test"),
                None,
                r#"{"sdp":"offer"}"#,
            )
        })
    };
    let (status, body) = new.join().unwrap();
    assert_eq!(status, 200);
    let id = json(&body)["id"].as_str().expect("an id").to_string();
    post(
        &format!("{base}/api/answer/test/{id}"),
        Some(TOKEN),
        r#"{"sdp":"answer"}"#,
    );
    assert_eq!(phone.join().unwrap().0, 200);
}

/// Posts an offer as coming from `address` through a proxy.
fn offer_from(base: &str, address: &str) -> u16 {
    let mut response = agent()
        .post(&format!("{base}/api/offer/test"))
        .header("X-Forwarded-For", &format!("203.0.113.9, {address}"))
        .send(r#"{"sdp":"x"}"#)
        .expect("harbour answers");
    let _ = response.body_mut().read_to_string();
    response.status().as_u16()
}

#[test]
fn displays_have_their_own_queues() {
    let base = start(quick());
    let phone = {
        let base = base.clone();
        thread::spawn(move || {
            post(
                &format!("{base}/api/offer/wall"),
                None,
                r#"{"sdp":"for wall"}"#,
            )
        })
    };
    // test's gangway sees nothing; wall's gets the offer.
    assert_eq!(get(&format!("{base}/api/dock/test"), Some(TOKEN)).0, 204);
    let offer = loop {
        let (status, body) = get(&format!("{base}/api/dock/wall"), Some(OTHER));
        if status == 200 {
            break json(&body);
        }
    };
    assert_eq!(offer["sdp"], "for wall");
    let id = offer["id"].as_str().expect("an id");
    // Only wall's gangway answers for wall.
    let url = format!("{base}/api/answer/wall/{id}");
    assert_eq!(post(&url, Some(TOKEN), r#"{"sdp":"a"}"#).0, 403);
    assert_eq!(
        post(
            &format!("{base}/api/answer/test/{id}"),
            Some(TOKEN),
            r#"{"sdp":"a"}"#
        )
        .0,
        404
    );
    assert_eq!(post(&url, Some(OTHER), r#"{"sdp":"a"}"#).0, 200);
    assert_eq!(phone.join().unwrap().0, 200);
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
    let base = start_with(timing, limits, false);
    let url = format!("{base}/api/offer/test");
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
    let base = start_with(timing, limits, true);
    assert_eq!(offer_from(&base, "198.51.100.1"), 504);
    assert_eq!(offer_from(&base, "198.51.100.1"), 429);
    // Another phone behind the same proxy.
    assert_eq!(offer_from(&base, "198.51.100.2"), 504);
    // Without the header there is no address to count.
    assert_eq!(
        post(&format!("{base}/api/offer/test"), None, r#"{"sdp":"x"}"#).0,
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
    let base = start_with(timing, limits, false);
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
        answer: Duration::from_secs(5),
        dock: Duration::from_secs(2),
    };
    let base = start_with(timing, limits, false);
    // Two gangways' requests wait; the newer ends the older one, so wait on
    // two displays.
    let waiting: Vec<_> = [("test", TOKEN), ("wall", OTHER)]
        .into_iter()
        .map(|(display, token)| {
            let base = base.clone();
            thread::spawn(move || get(&format!("{base}/api/dock/{display}"), Some(token)))
        })
        .collect();
    thread::sleep(Duration::from_millis(500));
    assert_eq!(get(&format!("{base}/d/test"), None).0, 503);
    for request in waiting {
        assert_eq!(request.join().unwrap().0, 204);
    }
    // Once they are done, harbour takes requests again.
    assert_eq!(get(&format!("{base}/d/test"), None).0, 200);
}
