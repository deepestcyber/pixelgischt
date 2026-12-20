//! Dev routes over HTTP (ADR 42): opened while allowed, a phone's offer
//! reaches the route's captain, the answer comes back, and the route goes
//! when closed, forbidden or left idle.

mod common;

use std::net::TcpListener;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use common::Captain;
use harbour::{Harbour, Limits, Settings, Timing};
use serde_json::Value;
use ureq::Agent;

fn start(timing: Timing, limits: Limits) -> (String, Arc<Harbour>) {
    let server = TcpListener::bind("127.0.0.1:0").expect("a free port");
    let addr = server.local_addr().expect("an address");
    let harbour = Harbour::single(
        Settings {
            forwarded: false,
            timing,
            limits,
            github: harbour::GITHUB.into(),
        },
        &Captain::new().public(),
    );
    {
        let harbour = Arc::clone(&harbour);
        thread::spawn(move || harbour::serve(server, &harbour));
    }
    (format!("http://{addr}"), harbour)
}

fn quick() -> Timing {
    Timing {
        answer: Duration::from_secs(5),
        dock: Duration::from_millis(300),
        ..Timing::default()
    }
}

fn agent() -> Agent {
    Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into()
}

/// Status and body of a request with `method`, the captain's `secret`, if
/// any, and `body` for a POST.
fn call(method: &str, url: &str, secret: Option<&str>, body: &str) -> (u16, String) {
    let agent = agent();
    let bearer = secret.map(|s| format!("Bearer {s}"));
    let response = match method {
        "GET" => {
            let mut request = agent.get(url);
            if let Some(b) = &bearer {
                request = request.header("Authorization", b);
            }
            request.call()
        }
        "DELETE" => {
            let mut request = agent.delete(url);
            if let Some(b) = &bearer {
                request = request.header("Authorization", b);
            }
            request.call()
        }
        _ => {
            let mut request = agent.post(url);
            if let Some(b) = &bearer {
                request = request.header("Authorization", b);
            }
            request.send(body)
        }
    };
    let mut response = response.expect("harbour answers");
    let status = response.status().as_u16();
    (
        status,
        response.body_mut().read_to_string().unwrap_or_default(),
    )
}

fn json(text: &str) -> Value {
    serde_json::from_str(text).expect("JSON")
}

/// Opens a route: its token and secret.
fn open(base: &str) -> (String, String) {
    let (status, body) = call("POST", &format!("{base}/api/dev"), None, "");
    assert_eq!(status, 200, "{body}");
    let opened = json(&body);
    (
        opened["token"].as_str().expect("a token").to_string(),
        opened["secret"].as_str().expect("a secret").to_string(),
    )
}

#[test]
fn routes_open_only_while_an_admin_allows_them() {
    let (base, harbour) = start(quick(), Limits::default());
    assert_eq!(harbour.dev_routes(), (false, 0));
    assert_eq!(call("POST", &format!("{base}/api/dev"), None, "").0, 403);
    harbour.allow_dev_routes(true).unwrap();
    let (status, body) = call("POST", &format!("{base}/api/dev"), None, "");
    assert_eq!((status, &json(&body)["idle"]), (200, &Value::from(60)));
    let (token, _) = open(&base);
    assert_eq!(harbour.dev_routes(), (true, 2));
    let (status, page) = call("GET", &format!("{base}/dev/{token}"), None, "");
    assert_eq!(status, 200);
    assert!(page.contains("RTCPeerConnection"));
    let (status, info) = call("GET", &format!("{base}/api/dev/{token}"), None, "");
    let info = json(&info);
    assert_eq!(status, 200);
    assert_eq!(info["name"].as_str(), Some(token.as_str()));
    assert_eq!(info["dev"], true);
    assert!(info["title"].is_string());
    // The page finds its way to the route's offers and description.
    for part in [
        "location.pathname.startsWith(\"/dev/\")",
        "\"/api/dev/\"",
        "\"/offer\"",
        // It says so, and restarts the game (ADR 42), on the controller
        // and beside it.
        "A game in development",
        "id=\"restart\"",
        "ask(\"restart\")",
        "action(label, \"restart\"",
        "body.dev #restart",
    ] {
        assert!(page.contains(part), "{part}");
    }
    // Unknown routes are not there.
    assert_eq!(
        call("GET", &format!("{base}/dev/0123456789abcdef"), None, "").0,
        404
    );
    // Forbidden: the route closes, and no other opens.
    harbour.allow_dev_routes(false).unwrap();
    assert_eq!(call("GET", &format!("{base}/dev/{token}"), None, "").0, 404);
    assert_eq!(call("POST", &format!("{base}/api/dev"), None, "").0, 403);
}

#[test]
fn an_offer_reaches_the_routes_captain_and_its_answer_the_phone() {
    let (base, harbour) = start(quick(), Limits::default());
    harbour.allow_dev_routes(true).unwrap();
    let (token, secret) = open(&base);
    let phone = {
        let url = format!("{base}/api/dev/{token}/offer");
        thread::spawn(move || call("POST", &url, None, r#"{"sdp":"offer"}"#))
    };
    let dock = format!("{base}/api/dev/{token}/dock");
    let offer = loop {
        let (status, body) = call("GET", &dock, Some(&secret), "");
        if status == 200 {
            break json(&body);
        }
        assert_eq!(status, 204);
    };
    assert_eq!(offer["sdp"], "offer");
    assert_eq!(offer["display"], token.as_str());
    let id = offer["id"].as_str().unwrap();
    let answer = format!("{base}/api/dev/{token}/answer/{id}");
    // Only with the route's secret.
    assert_eq!(
        call("POST", &answer, Some("wrong"), r#"{"sdp":"x"}"#).0,
        404
    );
    assert_eq!(call("POST", &answer, None, r#"{"sdp":"x"}"#).0, 404);
    assert_eq!(
        call("POST", &answer, Some(&secret), r#"{"sdp":"answer"}"#).0,
        200
    );
    let (status, body) = phone.join().unwrap();
    assert_eq!((status, json(&body)["sdp"].as_str()), (200, Some("answer")));
    // Answered once only.
    assert_eq!(
        call("POST", &answer, Some(&secret), r#"{"sdp":"again"}"#).0,
        404
    );
    // Without the secret, no offers.
    assert_eq!(call("GET", &dock, Some("wrong"), "").0, 404);
    assert_eq!(call("GET", &dock, None, "").0, 404);
}

#[test]
fn a_closed_route_is_gone_and_its_phones_hear_it() {
    let (base, harbour) = start(quick(), Limits::default());
    harbour.allow_dev_routes(true).unwrap();
    let (token, secret) = open(&base);
    let route = format!("{base}/api/dev/{token}");
    let phone = {
        let url = format!("{route}/offer");
        thread::spawn(move || call("POST", &url, None, r#"{"sdp":"offer"}"#))
    };
    thread::sleep(Duration::from_millis(200));
    // Not by another's hand.
    assert_eq!(call("DELETE", &route, Some("wrong"), "").0, 404);
    assert_eq!(call("DELETE", &route, Some(&secret), "").0, 200);
    assert_eq!(phone.join().unwrap().0, 404);
    assert_eq!(call("GET", &format!("{base}/dev/{token}"), None, "").0, 404);
    assert_eq!(
        call("GET", &format!("{route}/dock"), Some(&secret), "").0,
        404
    );
    assert_eq!(harbour.dev_routes(), (true, 0));
}

#[test]
fn a_route_stays_while_its_captain_asks_and_goes_when_it_stops() {
    // An idle time that a pause of a busy machine between two requests
    // stays well within.
    let idle = Duration::from_secs(3);
    let timing = Timing {
        dev_idle: idle,
        dock: Duration::from_secs(1),
        ..quick()
    };
    let (base, harbour) = start(timing, Limits::default());
    harbour.allow_dev_routes(true).unwrap();
    let (token, secret) = open(&base);
    let page = format!("{base}/dev/{token}");
    // Asking for offers, each a second long, for longer than its idle time.
    for _ in 0..5 {
        assert_eq!(
            call(
                "GET",
                &format!("{base}/api/dev/{token}/dock"),
                Some(&secret),
                ""
            )
            .0,
            204
        );
    }
    assert_eq!(call("GET", &page, None, "").0, 200);
    thread::sleep(idle + Duration::from_millis(500));
    assert_eq!(call("GET", &page, None, "").0, 404);
}

#[test]
fn the_limits_hold() {
    let limits = Limits {
        dev_routes: 3,
        dev_per_address: 2,
        dev_pending: 1,
        ..Limits::default()
    };
    let (base, harbour) = start(quick(), limits);
    harbour.allow_dev_routes(true).unwrap();
    let (token, _) = open(&base);
    open(&base);
    // Two from one address.
    assert_eq!(call("POST", &format!("{base}/api/dev"), None, "").0, 429);
    // One phone waiting at a time.
    let offer = format!("{base}/api/dev/{token}/offer");
    let first = {
        let offer = offer.clone();
        thread::spawn(move || call("POST", &offer, None, r#"{"sdp":"x"}"#))
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while harbour.offers_waiting() == 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "the first never waited"
        );
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(call("POST", &offer, None, r#"{"sdp":"y"}"#).0, 503);
    // Offers that do not fit.
    assert_eq!(call("POST", &offer, None, "no json").0, 400);
    let large = format!(r#"{{"sdp":"{}"}}"#, "x".repeat(harbour::MAX_BODY));
    assert_eq!(call("POST", &offer, None, &large).0, 413);
    harbour.allow_dev_routes(false).unwrap();
    assert_eq!(first.join().unwrap().0, 404);
}

#[test]
fn harbour_remembers_whether_they_are_allowed_but_no_route() {
    let dir = std::env::temp_dir().join(format!("harbour-dev-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("harbour.db");
    let settings = || Settings {
        forwarded: false,
        timing: quick(),
        limits: Limits::default(),
        github: harbour::GITHUB.into(),
    };
    let first = Harbour::new(settings(), harbour::db::Database::open(&path).unwrap()).unwrap();
    assert_eq!(first.dev_routes(), (false, 0));
    first.allow_dev_routes(true).unwrap();
    drop(first);
    let again = Harbour::new(settings(), harbour::db::Database::open(&path).unwrap()).unwrap();
    assert_eq!(again.dev_routes(), (true, 0));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn offers_to_one_route_are_limited_from_all_addresses() {
    let limits = Limits {
        dev_offers: 2,
        ..Limits::default()
    };
    let timing = Timing {
        answer: Duration::from_millis(100),
        ..quick()
    };
    let (base, harbour) = start(timing, limits);
    harbour.allow_dev_routes(true).unwrap();
    let (token, _) = open(&base);
    let (other, _) = open(&base);
    let offer = |token: &str| {
        call(
            "POST",
            &format!("{base}/api/dev/{token}/offer"),
            None,
            r#"{"sdp":"x"}"#,
        )
        .0
    };
    // No captain answers: 504, but counted.
    assert_eq!(offer(&token), 504);
    assert_eq!(offer(&token), 504);
    assert_eq!(offer(&token), 429);
    // Another route counts its own.
    assert_eq!(offer(&other), 504);
}
