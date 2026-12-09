//! The harbour office over HTTP: admins log in, make installations and
//! register their captains' keys, make and remove admins and change their
//! password.

mod common;

use std::sync::Arc;
use std::thread;
use std::time::Duration;

use common::Captain;
use harbour::admins;
use harbour::db::Database;
use harbour::{Harbour, Limits, Settings, Timing};
use tiny_http::Server;
use ureq::Agent;

const PASSWORD: &str = "correct horse battery";

/// harbour with admin anna and no installation.
fn start() -> String {
    start_with(false)
}

/// The same, behind a proxy when `forwarded`: the client is then the last
/// entry of `X-Forwarded-For`.
fn start_with(forwarded: bool) -> String {
    let server = Server::http("127.0.0.1:0").expect("a free port");
    let addr = server.server_addr().to_ip().expect("an IP address");
    let db = Database::in_memory().expect("SQLite in memory");
    admins::add(&db, "anna", PASSWORD).expect("a first admin");
    let harbour = Harbour::new(
        Settings {
            forwarded,
            timing: Timing {
                answer: Duration::from_secs(5),
                dock: Duration::from_millis(200),
            },
            limits: Limits::default(),
        },
        db,
    )
    .expect("harbour on a new database");
    thread::spawn(move || harbour::serve(server, &Arc::clone(&harbour)));
    format!("http://{addr}")
}

fn agent() -> Agent {
    Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into()
}

/// What came back: status, the Set-Cookie header if any, the body.
struct Answer {
    status: u16,
    cookie: Option<String>,
    location: Option<String>,
    body: String,
}

fn answer(mut response: ureq::http::Response<ureq::Body>) -> Answer {
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    let cookie = header("Set-Cookie");
    let location = header("Location");
    Answer {
        status: response.status().as_u16(),
        cookie,
        location,
        body: response.body_mut().read_to_string().unwrap_or_default(),
    }
}

fn get(url: &str, session: Option<&str>) -> Answer {
    let mut request = agent().get(url);
    if let Some(session) = session {
        request = request.header("Cookie", &format!("harbour_session={session}"));
    }
    answer(request.call().expect("harbour answers"))
}

fn post(url: &str, session: Option<&str>, form: &str) -> Answer {
    let mut request = agent()
        .post(url)
        .header("Content-Type", "application/x-www-form-urlencoded");
    if let Some(session) = session {
        request = request.header("Cookie", &format!("harbour_session={session}"));
    }
    answer(request.send(form).expect("harbour answers"))
}

/// The session token of a Set-Cookie header.
fn session_of(cookie: &str) -> String {
    let first = cookie.split(';').next().unwrap_or_default();
    first
        .strip_prefix("harbour_session=")
        .expect("the session cookie")
        .to_string()
}

fn login(base: &str, name: &str, password: &str) -> String {
    let form = format!("name={name}&password={}", password.replace(' ', "+"));
    let answer = post(&format!("{base}/admin/login"), None, &form);
    assert_eq!(answer.status, 303, "{}", answer.body);
    session_of(&answer.cookie.expect("a session cookie"))
}

/// Makes installation `name` and registers `captain`'s key with it, as
/// admin `session`; the status of registering.
fn install(base: &str, session: &str, name: &str, captain: &Captain) -> u16 {
    let made = post(
        &format!("{base}/admin/installations"),
        Some(session),
        &format!("name={name}"),
    );
    assert_eq!(made.status, 303, "{}", made.body);
    register(base, session, name, &captain.written())
}

/// Registers `key` with installation `name`, as admin `session`; the
/// status.
fn register(base: &str, session: &str, name: &str, key: &str) -> u16 {
    let form = format!("name={name}&key={}", key.replace(':', "%3A"));
    post(
        &format!("{base}/admin/installations/key"),
        Some(session),
        &form,
    )
    .status
}

fn docks(base: &str, token: &str) -> u16 {
    agent()
        .get(format!("{base}/api/dock?display=hall"))
        .header("Authorization", &format!("Bearer {token}"))
        .call()
        .expect("harbour answers")
        .status()
        .as_u16()
}

#[test]
fn an_admin_logs_in_with_a_strict_cookie_and_out_again() {
    let base = start();
    let page = get(&format!("{base}/admin"), None);
    assert_eq!(page.status, 200);
    assert!(page.body.contains("action=\"/admin/login\""));
    let wrong = post(
        &format!("{base}/admin/login"),
        None,
        "name=anna&password=wrong+horse+battery",
    );
    assert_eq!(wrong.status, 403);
    assert!(wrong.cookie.is_none());
    assert!(wrong.body.contains("Wrong name or password"));
    let right = post(
        &format!("{base}/admin/login"),
        None,
        "name=anna&password=correct+horse+battery",
    );
    assert_eq!(right.status, 303);
    assert_eq!(right.location.as_deref(), Some("/admin"));
    let cookie = right.cookie.unwrap();
    for part in ["Path=/admin", "HttpOnly", "Secure", "SameSite=Strict"] {
        assert!(cookie.contains(part), "{cookie}");
    }
    let session = session_of(&cookie);
    let overview = get(&format!("{base}/admin"), Some(&session));
    assert!(overview.body.contains("Logged in as <b>anna</b>"));
    // A made-up session is no session.
    let none = get(&format!("{base}/admin"), Some("made-up"));
    assert!(none.body.contains("action=\"/admin/login\""));
    let out = post(&format!("{base}/admin/logout"), Some(&session), "");
    assert_eq!(out.status, 303);
    assert!(out.cookie.unwrap().contains("Max-Age=0"));
    let after = get(&format!("{base}/admin"), Some(&session));
    assert!(after.body.contains("action=\"/admin/login\""));
}

#[test]
fn nothing_is_done_without_a_session() {
    let base = start();
    for path in [
        "installations",
        "installations/key",
        "admins",
        "admins/remove",
        "password",
        "logout",
    ] {
        let answer = post(&format!("{base}/admin/{path}"), None, "name=x");
        assert_eq!(answer.status, 403, "{path}");
    }
    let session = login(&base, "anna", PASSWORD);
    assert_eq!(
        get(&format!("{base}/admin/nothing"), Some(&session)).status,
        404
    );
    assert_eq!(
        post(&format!("{base}/admin/nothing"), Some(&session), "").status,
        404
    );
}

#[test]
fn an_admin_makes_installations_and_registers_their_captains_keys() {
    let base = start();
    let session = login(&base, "anna", PASSWORD);
    let made = post(
        &format!("{base}/admin/installations"),
        Some(&session),
        "name=hall",
    );
    assert_eq!(made.status, 303);
    let overview = get(&format!("{base}/admin"), Some(&session)).body;
    assert!(overview.contains("<td>hall</td>"), "{overview}");
    assert!(overview.contains("none yet"), "{overview}");
    // No key yet: no captain logs in for it.
    let first = Captain::new();
    assert_eq!(first.try_log_in_as(&base, &base[7..]).0, 403);
    assert_eq!(register(&base, &session, "hall", &first.written()), 303);
    let old = first.log_in(&base);
    assert_eq!(docks(&base, &old), 204);
    // Listed with its key and the display its captain named.
    let overview = get(&format!("{base}/admin"), Some(&session)).body;
    assert!(overview.contains(&first.written()), "{overview}");
    assert!(overview.contains("href=\"/d/hall\""), "{overview}");
    // Another key ends the old one and its sessions.
    let second = Captain::new();
    assert_eq!(register(&base, &session, "hall", &second.written()), 303);
    assert_eq!(docks(&base, &old), 403);
    assert_eq!(first.try_log_in_as(&base, &base[7..]).0, 403);
    assert_eq!(docks(&base, &second.log_in(&base)), 204);
    // A key that is none, another installation's, or no installation's.
    let bad = |name: &str, key: &str| {
        let form = format!("name={name}&key={}", key.replace(':', "%3A"));
        post(
            &format!("{base}/admin/installations/key"),
            Some(&session),
            &form,
        )
    };
    let nonsense = bad("hall", "nonsense");
    assert_eq!(nonsense.status, 400);
    assert!(nonsense.body.contains("The key"), "{}", nonsense.body);
    post(
        &format!("{base}/admin/installations"),
        Some(&session),
        "name=foyer",
    );
    let taken = bad("foyer", &second.written());
    assert_eq!(taken.status, 400);
    assert!(
        taken.body.contains("another installation"),
        "{}",
        taken.body
    );
    assert_eq!(bad("cellar", &Captain::new().written()).status, 400);
    // Taken and bad names are shown, not made.
    let again = post(
        &format!("{base}/admin/installations"),
        Some(&session),
        "name=hall",
    );
    assert_eq!(again.status, 400);
    assert!(again.body.contains("already"));
    let bad = post(
        &format!("{base}/admin/installations"),
        Some(&session),
        "name=%3Cb%3E",
    );
    assert_eq!(bad.status, 400);
    assert!(bad.body.contains("&lt;b&gt;"));
    assert!(!bad.body.contains("\"<b>\""));
}

#[test]
fn admins_make_and_remove_admins_and_change_their_password() {
    let base = start();
    let anna = login(&base, "anna", PASSWORD);
    let made = post(
        &format!("{base}/admin/admins"),
        Some(&anna),
        "name=bert&password=bert+has+a+password",
    );
    assert_eq!(made.status, 303);
    let short = post(
        &format!("{base}/admin/admins"),
        Some(&anna),
        "name=cleo&password=short",
    );
    assert_eq!(short.status, 400);
    let bert = login(&base, "bert", "bert has a password");
    // bert changes his password: a wrong current one does nothing.
    let wrong = post(
        &format!("{base}/admin/password"),
        Some(&bert),
        "current=nope&new=a+new+long+password",
    );
    assert_eq!(wrong.status, 400);
    assert!(wrong.body.contains("current password is wrong"));
    let changed = post(
        &format!("{base}/admin/password"),
        Some(&bert),
        "current=bert+has+a+password&new=a+new+long+password",
    );
    assert_eq!(changed.status, 303);
    // The old session ended, a new one came with the answer.
    let fresh = session_of(&changed.cookie.unwrap());
    assert!(
        get(&format!("{base}/admin"), Some(&bert))
            .body
            .contains("Log in")
    );
    assert!(
        get(&format!("{base}/admin"), Some(&fresh))
            .body
            .contains("Logged in as <b>bert</b>")
    );
    login(&base, "bert", "a new long password");
    // anna removes bert; his sessions end. The last admin stays.
    let removed = post(
        &format!("{base}/admin/admins/remove"),
        Some(&anna),
        "name=bert",
    );
    assert_eq!(removed.status, 303);
    assert!(
        get(&format!("{base}/admin"), Some(&fresh))
            .body
            .contains("Log in")
    );
    let last = post(
        &format!("{base}/admin/admins/remove"),
        Some(&anna),
        "name=anna",
    );
    assert_eq!(last.status, 400);
    assert!(last.body.contains("last admin"));
}

#[test]
fn too_many_failed_logins_are_refused_for_a_while() {
    let base = start();
    for _ in 0..harbour::office::FAILED_LOGINS {
        let answer = post(
            &format!("{base}/admin/login"),
            None,
            "name=anna&password=guess+guess+guess",
        );
        assert_eq!(answer.status, 403);
    }
    // Now even the right password is refused.
    let blocked = post(
        &format!("{base}/admin/login"),
        None,
        "name=anna&password=correct+horse+battery",
    );
    assert_eq!(blocked.status, 429);
    assert!(blocked.cookie.is_none());
}

/// A login from `from`, behind the proxy; the status.
fn login_from(base: &str, from: &str, password: &str) -> u16 {
    let form = format!("name=anna&password={}", password.replace(' ', "+"));
    let response = agent()
        .post(format!("{base}/admin/login"))
        .header("Content-Type", "application/x-www-form-urlencoded")
        .header("X-Forwarded-For", from)
        .send(&form)
        .expect("harbour answers");
    response.status().as_u16()
}

#[test]
fn failed_logins_from_elsewhere_do_not_lock_an_admin_out() {
    let base = start_with(true);
    for _ in 0..harbour::office::FAILED_LOGINS {
        assert_eq!(login_from(&base, "203.0.113.9", "guess guess guess"), 403);
    }
    assert_eq!(login_from(&base, "203.0.113.9", PASSWORD), 429);
    // The admin, from another address, gets in.
    assert_eq!(login_from(&base, "198.51.100.7", PASSWORD), 303);
    // IPv6 counts by /64: another address in it is the same sender.
    for _ in 0..harbour::office::FAILED_LOGINS {
        assert_eq!(
            login_from(&base, "2001:db8:1:2::1", "guess guess guess"),
            403
        );
    }
    assert_eq!(login_from(&base, "2001:db8:1:2::ffff", PASSWORD), 429);
    assert_eq!(login_from(&base, "2001:db8:1:3::1", PASSWORD), 303);
}

/// gangway redeems `ticket` with session `token`; status and body.
fn redeem(base: &str, token: &str, ticket: &str) -> (u16, String) {
    let mut response = agent()
        .post(format!("{base}/api/operator"))
        .header("Authorization", &format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .send(&format!(r#"{{"ticket":"{ticket}"}}"#))
        .expect("harbour answers");
    let status = response.status().as_u16();
    (
        status,
        response.body_mut().read_to_string().unwrap_or_default(),
    )
}

/// The ticket in a JSON answer.
fn ticket_in(body: &str) -> String {
    let value: serde_json::Value = serde_json::from_str(body).expect("JSON");
    value["ticket"].as_str().expect("a ticket").to_string()
}

#[test]
fn an_admin_gets_operator_tickets_that_gangway_redeems_once() {
    let base = start();
    // Not logged in: nobody, no ticket.
    assert_eq!(get(&format!("{base}/admin/me"), None).status, 403);
    assert_eq!(
        post(&format!("{base}/admin/ticket?display=hall"), None, "").status,
        403
    );
    let session = login(&base, "anna", PASSWORD);
    let me = get(&format!("{base}/admin/me"), Some(&session));
    assert_eq!(me.status, 200);
    assert!(me.body.contains(r#""admin":"anna""#), "{}", me.body);
    // Two installations, hall's captain names its display.
    let (hall, foyer) = (Captain::new(), Captain::new());
    assert_eq!(install(&base, &session, "hall", &hall), 303);
    assert_eq!(install(&base, &session, "foyer", &foyer), 303);
    let (hall, foyer) = (hall.log_in(&base), foyer.log_in(&base));
    assert_eq!(docks(&base, &hall), 204);
    let issued = post(
        &format!("{base}/admin/ticket?display=hall"),
        Some(&session),
        "",
    );
    assert_eq!(issued.status, 200, "{}", issued.body);
    let ticket = ticket_in(&issued.body);
    // Only hall's gangway, and only once.
    assert_eq!(redeem(&base, &foyer, &ticket).0, 404);
    let ticket = ticket_in(
        &post(
            &format!("{base}/admin/ticket?display=hall"),
            Some(&session),
            "",
        )
        .body,
    );
    let (status, body) = redeem(&base, &hall, &ticket);
    assert_eq!(status, 200);
    assert!(body.contains(r#""admin":"anna""#), "{body}");
    assert_eq!(redeem(&base, &hall, &ticket).0, 404);
    assert_eq!(redeem(&base, "no-captains-session", &ticket).0, 403);
    // No ticket for a display nobody has.
    assert_eq!(
        post(
            &format!("{base}/admin/ticket?display=cellar"),
            Some(&session),
            ""
        )
        .status,
        404
    );
}
