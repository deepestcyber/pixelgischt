//! The harbour office over HTTP: admins log in, make installations and
//! register their captains' keys, make and remove admins and change their
//! password.

mod common;

use std::net::TcpListener;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use common::Captain;
use harbour::admins;
use harbour::db::Database;
use harbour::{Harbour, Limits, Settings, Timing};
use ureq::Agent;

const PASSWORD: &str = "correct horse battery";

/// harbour with admin anna and no installation.
fn start() -> String {
    start_with(false)
}

/// The same, behind a proxy when `forwarded`: the client is then the last
/// entry of `X-Forwarded-For`.
fn start_with(forwarded: bool) -> String {
    start_at(forwarded, harbour::GITHUB)
}

/// The same, with games' archives from `github`.
fn start_at(forwarded: bool, github: &str) -> String {
    let server = TcpListener::bind("127.0.0.1:0").expect("a free port");
    let addr = server.local_addr().expect("an address");
    let db = Database::in_memory().expect("SQLite in memory");
    admins::add(&db, "anna", PASSWORD).expect("a first admin");
    let harbour = Harbour::new(
        Settings {
            forwarded,
            timing: Timing {
                answer: Duration::from_secs(5),
                dock: Duration::from_millis(200),
                ..Timing::default()
            },
            limits: Limits::default(),
            github: github.into(),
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

/// The display form's fields, url-encoded.
fn display_form(name: &str, address: &str, title: &str, description: &str) -> String {
    let encode = |text: &str| {
        text.bytes()
            .map(|b| match b {
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' => (b as char).to_string(),
                b => format!("%{b:02X}"),
            })
            .collect::<String>()
    };
    format!(
        "name={}&address={}&title={}&description={}",
        encode(name),
        encode(address),
        encode(title),
        encode(description)
    )
}

/// Adds display `name` to installation `installation`, as admin `session`;
/// the status.
fn add_display(base: &str, session: &str, installation: &str, name: &str) -> u16 {
    let form = display_form(name, "10.0.0.5:1337", "Hall", "");
    post(
        &format!("{base}/admin/installations/{installation}/displays"),
        Some(session),
        &form,
    )
    .status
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
    let form = format!("key={}", key.replace(':', "%3A"));
    post(
        &format!("{base}/admin/installations/{name}/key"),
        Some(session),
        &form,
    )
    .status
}

fn docks(base: &str, token: &str) -> u16 {
    agent()
        .get(format!("{base}/api/dock"))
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
    // The name is where typing starts.
    assert!(
        page.body
            .contains(r#"<input name="name" autocomplete="username" autofocus required>"#),
        "{}",
        page.body
    );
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
        "installations/hall/key",
        "installations/hall/key/name",
        "installations/hall/remove",
        "default",
        "installations/hall/displays",
        "installations/hall/join",
        "displays/foyer",
        "displays/foyer/remove",
        "displays/foyer/hidden",
        "admins",
        "admins/anna/remove",
        "password",
        "logout",
    ] {
        let answer = post(&format!("{base}/admin/{path}"), None, "name=x");
        assert_eq!(answer.status, 403, "{path}");
    }
    for path in ["installations/hall", "displays/foyer", "admins", "password"] {
        let answer = get(&format!("{base}/admin/{path}"), None);
        assert_eq!(answer.status, 403, "{path}");
        assert!(answer.body.contains("action=\"/admin/login\""), "{path}");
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
    assert_eq!(made.location.as_deref(), Some("/admin/installations/hall"));
    let home = get(&format!("{base}/admin"), Some(&session)).body;
    assert!(
        home.contains("href=\"/admin/installations/hall\">hall</a>"),
        "{home}"
    );
    assert!(home.contains("No captain's key yet"), "{home}");
    assert!(home.contains("no display"), "{home}");
    let page = || get(&format!("{base}/admin/installations/hall"), Some(&session));
    assert_eq!(page().status, 200);
    assert!(page().body.contains("None yet: no captain logs in"));
    // Sailors follow the captain with harbour's URL, as the browser has it.
    assert!(
        page().body.contains(&format!(
            "<code>sailor --harbour {base}/api/crew/hall</code>"
        )),
        "{}",
        page().body
    );
    assert!(page().body.contains("has not said where it takes them"));
    // No key yet: no captain logs in for it.
    let first = Captain::new();
    assert_eq!(first.try_log_in_as(&base, &base[7..]).0, 403);
    assert_eq!(register(&base, &session, "hall", &first.written()), 303);
    let old = first.log_in(&base);
    assert_eq!(docks(&base, &old), 204);
    // The captain tells where sailors reach it.
    let told = agent()
        .post(format!("{base}/api/crew"))
        .header("Authorization", &format!("Bearer {old}"))
        .send(r#"{"address":"10.0.0.9:1339"}"#)
        .expect("harbour answers");
    assert_eq!(told.status().as_u16(), 200);
    let crew = || get(&format!("{base}/api/crew/hall"), None).body;
    assert!(crew().contains("10.0.0.9:1339"), "{}", crew());
    assert_eq!(add_display(&base, &session, "hall", "hall"), 303);
    // Shown with its key, where it takes sailors, and its display.
    let shown = page().body;
    assert!(shown.contains(&first.written()), "{shown}");
    assert!(shown.contains("<code>10.0.0.9:1339</code>"), "{shown}");
    assert!(shown.contains("href=\"/d/hall\""), "{shown}");
    let home = get(&format!("{base}/admin"), Some(&session)).body;
    assert!(home.contains("Captain's key registered"), "{home}");
    assert!(home.contains("1 display"), "{home}");
    // Another key ends the old one and its sessions.
    let second = Captain::new();
    assert_eq!(register(&base, &session, "hall", &second.written()), 303);
    assert_eq!(docks(&base, &old), 403);
    // Where the old captain was is no longer told, its pin gone with it.
    assert!(crew().contains("\"address\":null"), "{}", crew());
    let pin = pixelgischt::login::write_pin(&pixelgischt::login::pin(&second.public()));
    assert!(crew().contains(&pin), "{}", crew());
    assert_eq!(first.try_log_in_as(&base, &base[7..]).0, 403);
    assert_eq!(docks(&base, &second.log_in(&base)), 204);
    // A key that is none, another installation's, or no installation's.
    let bad = |name: &str, key: &str| {
        let form = format!("key={}", key.replace(':', "%3A"));
        post(
            &format!("{base}/admin/installations/{name}/key"),
            Some(&session),
            &form,
        )
    };
    let nonsense = bad("hall", "nonsense");
    assert_eq!(nonsense.status, 400);
    assert!(nonsense.body.contains("The key"), "{}", nonsense.body);
    // The form stays open to try again.
    assert!(
        nonsense.body.contains("<details open>"),
        "{}",
        nonsense.body
    );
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
    assert_eq!(bad("cellar", &Captain::new().written()).status, 404);
    assert_eq!(
        get(
            &format!("{base}/admin/installations/cellar"),
            Some(&session)
        )
        .status,
        404
    );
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
    assert!(bad.body.contains("&#60;b&#62;"), "{}", bad.body);
    assert!(!bad.body.contains("\"<b>\""));
    // What was entered stays in the form, open.
    assert!(bad.body.contains("<details open>"), "{}", bad.body);
}

#[test]
fn sailors_naming_no_installation_follow_the_default() {
    let base = start();
    let session = login(&base, "anna", PASSWORD);
    let crew = || get(&format!("{base}/api/crew"), None);
    // No installation, then none chosen.
    let none = crew();
    assert_eq!(none.status, 404);
    assert!(
        none.body.contains("no default installation"),
        "{}",
        none.body
    );
    assert!(
        !get(&format!("{base}/admin"), Some(&session))
            .body
            .contains("Default for sailors")
    );
    let hall = Captain::new();
    assert_eq!(install(&base, &session, "hall", &hall), 303);
    assert_eq!(
        post(
            &format!("{base}/admin/installations"),
            Some(&session),
            "name=foyer"
        )
        .status,
        303
    );
    assert_eq!(crew().status, 404);
    let home = || get(&format!("{base}/admin"), Some(&session)).body;
    assert!(home().contains("Default for sailors"), "{}", home());
    assert!(!home().contains("(default)"), "{}", home());
    let choose = |name: &str| {
        post(
            &format!("{base}/admin/default"),
            Some(&session),
            &format!("installation={name}"),
        )
    };
    // Foyer has no captain's key yet: said so.
    assert_eq!(choose("foyer").status, 303);
    assert!(
        home().contains("foyer</a> <small>(default)</small>"),
        "{}",
        home()
    );
    let keyless = crew();
    assert_eq!(keyless.status, 404);
    assert!(
        keyless.body.contains("no captain's key registered"),
        "{}",
        keyless.body
    );
    // Hall: as /api/crew/hall.
    assert_eq!(choose("hall").status, 303);
    let token = hall.log_in(&base);
    let told = agent()
        .post(format!("{base}/api/crew"))
        .header("Authorization", &format!("Bearer {token}"))
        .send(r#"{"address":"10.0.0.9:1339"}"#)
        .expect("harbour answers");
    assert_eq!(told.status().as_u16(), 200);
    let default = crew();
    assert_eq!(default.status, 200);
    assert!(default.body.contains("10.0.0.9:1339"), "{}", default.body);
    assert_eq!(
        default.body,
        get(&format!("{base}/api/crew/hall"), None).body
    );
    assert!(
        home().contains("hall</a> <small>(default)</small>"),
        "{}",
        home()
    );
    assert!(
        home().contains(r#"<option value="hall" selected>"#),
        "{}",
        home()
    );
    // Its page says the short way; the other's does not.
    let page = |name: &str| {
        get(
            &format!("{base}/admin/installations/{name}"),
            Some(&session),
        )
        .body
    };
    assert!(
        page("hall").contains(&format!("also with <code>sailor --harbour {base}</code>")),
        "{}",
        page("hall")
    );
    assert!(!page("foyer").contains("As the default installation"));
    // Unknown: nothing changes.
    assert_eq!(choose("attic").status, 400);
    assert_eq!(crew().status, 200);
    // None again.
    assert_eq!(choose("").status, 303);
    assert_eq!(crew().status, 404);
}

#[test]
fn an_admin_removes_an_installation_and_its_captain_goes() {
    let base = start();
    let session = login(&base, "anna", PASSWORD);
    let (hall, foyer) = (Captain::new(), Captain::new());
    assert_eq!(install(&base, &session, "hall", &hall), 303);
    assert_eq!(install(&base, &session, "foyer", &foyer), 303);
    assert_eq!(add_display(&base, &session, "hall", "wall"), 303);
    assert_eq!(add_display(&base, &session, "foyer", "door"), 303);
    assert_eq!(
        post(
            &format!("{base}/admin/default"),
            Some(&session),
            "installation=hall"
        )
        .status,
        303
    );
    let token = hall.log_in(&base);
    assert_eq!(docks(&base, &token), 204);
    let other = foyer.log_in(&base);
    let remove = |confirm: &str| {
        post(
            &format!("{base}/admin/installations/hall/remove"),
            Some(&session),
            &format!("confirm={confirm}"),
        )
    };
    let page = get(&format!("{base}/admin/installations/hall"), Some(&session)).body;
    assert!(page.contains("Remove hall"), "{page}");
    // Not without its name typed.
    for wrong in ["", "foyer", "Hall"] {
        let refused = remove(wrong);
        assert_eq!(refused.status, 400, "{wrong}");
        assert!(
            refused.body.contains("Type hall to remove it."),
            "{}",
            refused.body
        );
        assert!(refused.body.contains("<details open>"), "{}", refused.body);
    }
    assert_eq!(docks(&base, &token), 204);
    // Not without a session.
    assert_eq!(
        post(
            &format!("{base}/admin/installations/hall/remove"),
            None,
            "confirm=hall"
        )
        .status,
        403
    );
    let removed = remove("hall");
    assert_eq!(removed.status, 303, "{}", removed.body);
    assert_eq!(removed.location.as_deref(), Some("/admin"));
    // Gone: from the office, its display, its crew, the default.
    let home = get(&format!("{base}/admin"), Some(&session)).body;
    assert!(!home.contains("/admin/installations/hall\""), "{home}");
    assert!(home.contains("/admin/installations/foyer\""), "{home}");
    assert_eq!(
        get(&format!("{base}/admin/installations/hall"), Some(&session)).status,
        404
    );
    assert_eq!(get(&format!("{base}/d/wall"), None).status, 404);
    assert!(!get(&format!("{base}/"), None).body.contains("/d/wall"));
    assert_eq!(get(&format!("{base}/api/crew/hall"), None).status, 404);
    assert_eq!(get(&format!("{base}/api/crew"), None).status, 404);
    // Its captain is logged out and turned away; the other stays.
    assert_eq!(docks(&base, &token), 403);
    assert_eq!(hall.try_log_in_as(&base, &base[7..]).0, 403);
    assert_eq!(docks(&base, &other), 204);
    assert_eq!(get(&format!("{base}/d/door"), None).status, 200);
    assert_eq!(remove("hall").status, 404);
}

#[test]
fn an_admin_names_the_captains_key_and_renames_it() {
    let base = start();
    let session = login(&base, "anna", PASSWORD);
    assert_eq!(install(&base, &session, "hall", &Captain::new()), 303);
    let page = || get(&format!("{base}/admin/installations/hall"), Some(&session)).body;
    let home = || get(&format!("{base}/admin"), Some(&session)).body;
    assert!(home().contains("Captain's key registered"), "{}", home());
    assert!(page().contains("Give it a name"), "{}", page());
    // With a new key.
    let key = Captain::new().written().replace(':', "%3A");
    let keyed = post(
        &format!("{base}/admin/installations/hall/key"),
        Some(&session),
        &format!("key={key}&name=laptop+%3Cb%3Eof%3C%2Fb%3E+the+hall"),
    );
    assert_eq!(keyed.status, 303, "{}", keyed.body);
    // Escaped, on the installation's page and the front page.
    let named = "laptop &#60;b&#62;of&#60;/b&#62; the hall";
    assert!(
        page().contains(&format!("<p><b>{named}</b></p>")),
        "{}",
        page()
    );
    assert!(
        home().contains(&format!("Captain's key <b>{named}</b>")),
        "{}",
        home()
    );
    // Renamed, the key kept.
    let rename = |name: &str| {
        post(
            &format!("{base}/admin/installations/hall/key/name"),
            Some(&session),
            &format!("name={name}"),
        )
    };
    assert_eq!(rename("old+laptop").status, 303);
    assert!(page().contains("<p><b>old laptop</b></p>"), "{}", page());
    assert!(page().contains(&key.replace("%3A", ":")), "{}", page());
    // Too long, here and with a key; the name stays.
    let long = "x".repeat(harbour::installations::MAX_KEY_NAME + 1);
    let refused = rename(&long);
    assert_eq!(refused.status, 400);
    assert!(
        refused.body.contains("the key&#39;s name"),
        "{}",
        refused.body
    );
    let refused = post(
        &format!("{base}/admin/installations/hall/key"),
        Some(&session),
        &format!(
            "key={}&name={long}",
            Captain::new().written().replace(':', "%3A")
        ),
    );
    assert_eq!(refused.status, 400);
    assert!(page().contains("<p><b>old laptop</b></p>"), "{}", page());
    assert!(page().contains(&key.replace("%3A", ":")), "{}", page());
    // Emptied: no name shown.
    assert_eq!(rename("").status, 303);
    assert!(home().contains("Captain's key registered"), "{}", home());
    assert_eq!(
        post(
            &format!("{base}/admin/installations/attic/key/name"),
            Some(&session),
            "name=x"
        )
        .status,
        404
    );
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
    assert_eq!(made.location.as_deref(), Some("/admin/admins"));
    let listed = get(&format!("{base}/admin/admins"), Some(&anna)).body;
    assert!(listed.contains("anna <small>(you)</small>"), "{listed}");
    assert!(
        listed.contains("action=\"/admin/admins/bert/remove\""),
        "{listed}"
    );
    let short = post(
        &format!("{base}/admin/admins"),
        Some(&anna),
        "name=cleo&password=short",
    );
    assert_eq!(short.status, 400);
    assert!(short.body.contains("value=\"cleo\""), "{}", short.body);
    let bert = login(&base, "bert", "bert has a password");
    assert_eq!(
        get(&format!("{base}/admin/password"), Some(&bert)).status,
        200
    );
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
    let removed = post(&format!("{base}/admin/admins/bert/remove"), Some(&anna), "");
    assert_eq!(removed.status, 303);
    assert!(
        get(&format!("{base}/admin"), Some(&fresh))
            .body
            .contains("Log in")
    );
    let last = post(&format!("{base}/admin/admins/anna/remove"), Some(&anna), "");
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
    assert_eq!(add_display(&base, &session, "hall", "hall"), 303);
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

#[test]
fn an_admin_adds_changes_renames_and_removes_displays() {
    let base = start();
    let session = login(&base, "anna", PASSWORD);
    post(
        &format!("{base}/admin/installations"),
        Some(&session),
        "name=hall",
    );
    let add = |installation: &str, form: String| {
        post(
            &format!("{base}/admin/installations/{installation}/displays"),
            Some(&session),
            &form,
        )
    };
    let added = add(
        "hall",
        display_form(
            "foyer",
            "[fd00::5]:1337",
            "Foyer im 1. OG",
            "Left <b>of</b> the stairs.",
        ),
    );
    assert_eq!(added.status, 303, "{}", added.body);
    assert_eq!(added.location.as_deref(), Some("/admin/installations/hall"));
    let hall = || get(&format!("{base}/admin/installations/hall"), Some(&session)).body;
    let shown = hall();
    assert!(shown.contains(">Foyer im 1. OG</a>"), "{shown}");
    assert!(shown.contains("<code>[fd00::5]:1337</code>"), "{shown}");
    assert!(shown.contains("href=\"/admin/displays/foyer\""), "{shown}");
    // The phones see title and description, as text.
    let info = get(&format!("{base}/api/display/foyer"), None).body;
    assert!(info.contains("Left <b>of</b> the stairs."), "{info}");
    let index = get(&format!("{base}/"), None).body;
    assert!(index.contains(">Foyer im 1. OG</a>"), "{index}");
    // What does not fit is shown, not added.
    for (form, says) in [
        (
            display_form("foyer", "10.0.0.6:1337", "Again", ""),
            "already",
        ),
        (
            display_form("wall", "[fe80::1]:1337", "Wall", ""),
            "link-local",
        ),
        (display_form("wall", "10.0.0.6", "Wall", ""), "HOST:PORT"),
        (display_form("wall", "10.0.0.6:1337", "", ""), "title"),
        (
            display_form("Wall", "10.0.0.6:1337", "Wall", ""),
            "lower-case",
        ),
    ] {
        let refused = add("hall", form.clone());
        assert_eq!(refused.status, 400, "{form}");
        assert!(refused.body.contains(says), "{says}: {}", refused.body);
        assert!(refused.body.contains("<details open>"), "{form}");
    }
    let nowhere = add("cellar", display_form("wall", "10.0.0.6:1337", "Wall", ""));
    assert_eq!(nowhere.status, 404);
    // The page to change it, filled in and escaped.
    let page = get(&format!("{base}/admin/displays/foyer"), Some(&session));
    assert_eq!(page.status, 200);
    assert!(
        page.body.contains("value=\"Foyer im 1. OG\""),
        "{}",
        page.body
    );
    assert!(
        page.body
            .contains("Left &#60;b&#62;of&#60;/b&#62; the stairs.</textarea>")
    );
    assert!(
        page.body
            .contains("href=\"/admin/installations/hall\">Back to hall</a>")
    );
    assert_eq!(
        get(&format!("{base}/admin/displays/cellar"), Some(&session)).status,
        404
    );
    let change = |old: &str, form: String| {
        post(
            &format!("{base}/admin/displays/{old}"),
            Some(&session),
            &form,
        )
    };
    // Changed in place.
    let changed = change("foyer", display_form("foyer", "wall.lan:1234", "Foyer", ""));
    assert_eq!(changed.status, 303, "{}", changed.body);
    assert_eq!(
        changed.location.as_deref(),
        Some("/admin/installations/hall")
    );
    assert!(hall().contains("<code>wall.lan:1234</code>"));
    // A rename asks first, and keeps what was entered.
    let asked = change("foyer", display_form("lobby", "wall.lan:1234", "Lobby", ""));
    assert_eq!(asked.status, 400);
    assert!(
        asked.body.contains("QR code: /d/foyer stops working"),
        "{}",
        asked.body
    );
    assert!(asked.body.contains("value=\"lobby\"") && asked.body.contains("name=\"confirm\""));
    assert_eq!(get(&format!("{base}/d/foyer"), None).status, 200);
    let renamed = change(
        "foyer",
        format!(
            "{}&confirm=yes",
            display_form("lobby", "wall.lan:1234", "Lobby", "")
        ),
    );
    assert_eq!(renamed.status, 303, "{}", renamed.body);
    assert_eq!(get(&format!("{base}/d/foyer"), None).status, 404);
    assert_eq!(get(&format!("{base}/d/lobby"), None).status, 200);
    // A bad change is shown on the display's page.
    let bad = change("lobby", display_form("lobby", "nonsense", "Lobby", ""));
    assert_eq!(bad.status, 400);
    assert!(bad.body.contains("HOST:PORT") && bad.body.contains("value=\"nonsense\""));
    // Removed.
    let remove = |name: &str| {
        post(
            &format!("{base}/admin/displays/{name}/remove"),
            Some(&session),
            "",
        )
    };
    let removed = remove("lobby");
    assert_eq!(removed.status, 303);
    assert_eq!(
        removed.location.as_deref(),
        Some("/admin/installations/hall")
    );
    assert_eq!(get(&format!("{base}/d/lobby"), None).status, 404);
    assert_eq!(remove("lobby").status, 404);
}

#[test]
fn behind_the_proxy_sailors_follow_harbour_over_https() {
    let base = start_with(true);
    let response = agent()
        .post(format!("{base}/admin/login"))
        .header("Content-Type", "application/x-www-form-urlencoded")
        .header("X-Forwarded-For", "198.51.100.7")
        .send("name=anna&password=correct+horse+battery")
        .expect("harbour answers");
    let session = session_of(
        answer(response)
            .cookie
            .as_deref()
            .expect("a session cookie"),
    );
    post(
        &format!("{base}/admin/installations"),
        Some(&session),
        "name=hall",
    );
    let page = agent()
        .get(format!("{base}/admin/installations/hall"))
        .header("Cookie", &format!("harbour_session={session}"))
        .header("Host", "harbour.example.org")
        .call()
        .expect("harbour answers");
    let body = answer(page).body;
    assert!(
        body.contains("sailor --harbour https://harbour.example.org/api/crew/hall"),
        "{body}"
    );
}

/// Posts `telemetry` as the captain with session `token`; the status.
fn post_telemetry(base: &str, token: &str, telemetry: &str) -> u16 {
    agent()
        .post(format!("{base}/api/telemetry"))
        .header("Authorization", &format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .send(telemetry)
        .expect("harbour answers")
        .status()
        .as_u16()
}

#[test]
fn admins_watch_what_each_captain_measured() {
    let base = start();
    let session = login(&base, "anna", PASSWORD);
    let (hall, foyer) = (Captain::new(), Captain::new());
    assert_eq!(install(&base, &session, "hall", &hall), 303);
    assert_eq!(install(&base, &session, "foyer", &foyer), 303);
    let live = |name: &str| {
        get(
            &format!("{base}/admin/installations/{name}/telemetry"),
            Some(&session),
        )
    };
    // Nothing yet.
    let page = live("hall");
    assert_eq!(page.status, 200);
    assert!(
        page.body.contains("No numbers from the captain yet"),
        "{}",
        page.body
    );
    assert!(
        page.body
            .contains(r#"<meta http-equiv="refresh" content="2">"#)
    );
    let installation = get(&format!("{base}/admin/installations/hall"), Some(&session));
    assert!(
        installation
            .body
            .contains("/admin/installations/hall/telemetry")
    );
    // Only a captain posts, and only what passes the check.
    let telemetry = r#"{"game_loop":{"ticks":30,"missed":3,"tick":{"median":1.5,"max":48.0},"helm":null,"calls":9},
        "phones":[{"player":2,"name":"<b>Bo</b>","received":60,"lost":1,"stale":0,"dropped":5,
          "delay":{"median":4.0,"max":250.0},"report":{"frames":60.0,"sent":60.0,"buffered":512,"rtt":31.0,"hidden":true}}],
        "sailors":[{"name":"deck","protocol":1,"software":"0.1.0","watch":{"batches":15,"late_median":0.5,"late_max":12.0,"round":800.0}}],
        "sounding":{"display":"hall-wall","age":130,"threshold":0.35,
          "steps":[{"pixels":256,"share":0.97},{"pixels":512,"share":0.2}],"reach":{"about":380},"pixels":3800},
        "numbers":{"scene":12000,"rate":800000,"reach":{"about":380},"sounded":130,"sailors":1,"pixels":3800}}"#;
    assert_eq!(post_telemetry(&base, "no-captains-session", telemetry), 403);
    let hall = hall.log_in(&base);
    let bad = r#"{"game_loop":null,"phones":[],"sailors":[{"name":"<b>","protocol":1,"software":"0.1.0","watch":{"batches":0,"late_median":0.0,"late_max":0.0,"round":null}}],"numbers":{"scene":0,"rate":0,"reach":null,"sounded":null,"sailors":0,"pixels":0}}"#;
    assert_eq!(post_telemetry(&base, &hall, bad), 400);
    let bad = r#"{"game_loop":null,"phones":[],"sailors":[],
        "sounding":{"display":"<b>","age":0,"threshold":0.35,"steps":[],"reach":null,"pixels":0},"numbers":{"scene":0,"rate":0,"reach":null,"sounded":null,"sailors":0,"pixels":0}}"#;
    assert_eq!(post_telemetry(&base, &hall, bad), 400);
    assert_eq!(post_telemetry(&base, &hall, telemetry), 200);
    // The admin sees it, escaped, on hall's page only.
    let page = live("hall").body;
    for shown in [
        "<span class=\"warn\">behind</span>",
        "1.5 / 48 ms",
        "&#60;b&#62;Bo&#60;/b&#62; (player 2)",
        "<span class=\"warn\">trouble</span>",
        "4.0 / 250 ms",
        "31 ms",
        "512 B",
        "was hidden",
        "<header>deck</header>",
        "<dt>Version</dt><dd>0.1.0, protocol 1</dd>",
        "0.5 / 12 ms",
        "800 ms",
        "Sounding of hall-wall",
        "<dt>Scene</dt><dd>12.0 k px</dd>",
        "<dt>Crew</dt><dd>800.0 k px/s, 1 sailor</dd>",
        "<span class=\"warn\">scene over reach</span>",
        "about 380 px",
        "2 min ago",
        "<dt>512 px</dt><dd><span class=\"warn\">20 %</span></dd>",
        "<dt>256 px</dt><dd>97 %</dd>",
    ] {
        assert!(page.contains(shown), "{shown} in {page}");
    }
    assert!(!page.contains("<b>Bo"));
    assert!(
        live("foyer")
            .body
            .contains("No numbers from the captain yet")
    );
    let without = r#"{"game_loop":null,"phones":[],"sailors":[],"sounding":null,"numbers":{"scene":0,"rate":0,"reach":null,"sounded":null,"sailors":0,"pixels":0}}"#;
    let foyer = foyer.log_in(&base);
    assert_eq!(post_telemetry(&base, &foyer, without), 200);
    assert!(
        live("foyer")
            .body
            .contains("No sounding of the display yet")
    );
    let installation = get(&format!("{base}/admin/installations/hall"), Some(&session)).body;
    assert!(installation.contains("1 phone, 1 sailor"), "{installation}");
    assert!(
        installation.contains("the game loop is behind"),
        "{installation}"
    );
    // Admins only; no such installation.
    let outside = get(&format!("{base}/admin/installations/hall/telemetry"), None);
    assert_eq!(outside.status, 403);
    assert!(!outside.body.contains("deck"));
    assert_eq!(live("cellar").status, 404);
}

/// An archive as GitHub makes it: a global pax header naming `commit`,
/// everything in one top directory.
fn archive(commit: &str, files: &[(&str, &[u8])]) -> Vec<u8> {
    let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(gz);
    let record = format!("comment={commit}\n");
    let data = format!("{} {record}", record.len() + 3);
    let mut header = tar::Header::new_ustar();
    header.set_path("pax_global_header").expect("in the test");
    header.set_entry_type(tar::EntryType::XGlobalHeader);
    header.set_size(data.len() as u64);
    header.set_cksum();
    tar.append(&header, data.as_bytes()).expect("in the test");
    for (path, content) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(content.len() as u64);
        header.set_mode(0o644);
        tar.append_data(&mut header, format!("top/{path}"), *content)
            .expect("in the test");
    }
    tar.into_inner()
        .expect("in the test")
        .finish()
        .expect("in the test")
}

/// Archives by URL path, changed as the test goes.
type Archives = Arc<std::sync::Mutex<std::collections::HashMap<String, Vec<u8>>>>;

/// A stand-in for GitHub serving `Archives`.
fn github() -> (String, Archives) {
    let server = tiny_http::Server::http("127.0.0.1:0").expect("in the test");
    let base = format!(
        "http://{}",
        server.server_addr().to_ip().expect("in the test")
    );
    let archives = Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()));
    let served = Arc::clone(&archives);
    thread::spawn(move || {
        for request in server.incoming_requests() {
            let found = served
                .lock()
                .expect("in the test")
                .get(request.url())
                .cloned();
            let response = match found {
                Some(bytes) => tiny_http::Response::from_data(bytes),
                None => tiny_http::Response::from_data(Vec::new()).with_status_code(404),
            };
            let _ = request.respond(response);
        }
    });
    (base, archives)
}

const OLD: &str = "0123456789abcdef0123456789abcdef01234567";
const NEW: &str = "fedcba9876543210fedcba9876543210fedcba98";

/// A PNG file of a grey square `side` pixels across, made by hand with
/// flate2.
fn icon(side: u32) -> Vec<u8> {
    use std::io::Write;
    let chunk = |png: &mut Vec<u8>, kind: &[u8], data: &[u8]| {
        png.extend((data.len() as u32).to_be_bytes());
        let mut crc = flate2::Crc::new();
        crc.update(kind);
        crc.update(data);
        png.extend(kind);
        png.extend(data);
        png.extend(crc.sum().to_be_bytes());
    };
    let mut header = Vec::new();
    header.extend(side.to_be_bytes());
    header.extend(side.to_be_bytes());
    header.extend([8, 0, 0, 0, 0]);
    let mut rows = Vec::new();
    for _ in 0..side {
        rows.push(0);
        rows.extend(std::iter::repeat_n(0x40, side as usize));
    }
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    zlib.write_all(&rows).expect("in the test");
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut png, b"IHDR", &header);
    chunk(&mut png, b"IDAT", &zlib.finish().expect("in the test"));
    chunk(&mut png, b"IEND", &[]);
    png
}

fn race(commit: &str, name: &str) -> Vec<u8> {
    archive(
        commit,
        &[
            (
                "race/pixelgischt.toml",
                format!(
                    "name = \"{name}\"\nentry = \"main.luau\"\nplayers = [2, 4]\n\
                     description = \"{name} round the buoys.\"\nauthors = [\"Anna\", \"Bo\"]\n\
                     instructions = \"Steer.\\nFire.\"\nicon = \"icon.png\"\n\
                     version = \"1.1\"\nchangelog = \"CHANGELOG.md\"\n"
                )
                .as_bytes(),
            ),
            ("race/icon.png", &icon(16)),
            ("race/CHANGELOG.md", b"# 1.1\n- Faster."),
            ("race/main.luau", b"-- race"),
            (
                "idle/pixelgischt.toml",
                b"name = \"Idle\"\nentry = \"i.luau\"\nplayers = [1, 1]\n",
            ),
            ("idle/i.luau", b"-- idle"),
        ],
    )
}

/// The games as the captain with session `token` gets them.
fn listed(base: &str, token: &str) -> serde_json::Value {
    let mut response = agent()
        .get(format!("{base}/api/games"))
        .header("Authorization", &format!("Bearer {token}"))
        .call()
        .expect("harbour answers");
    assert_eq!(response.status().as_u16(), 200);
    serde_json::from_str(&response.body_mut().read_to_string().expect("in the test"))
        .expect("in the test")
}

#[test]
fn admins_enter_games_from_github_and_pick_a_figurehead() {
    let (site, archives) = github();
    archives
        .lock()
        .unwrap()
        .insert("/anna/games/archive/main.tar.gz".into(), race(OLD, "Race"));
    archives
        .lock()
        .unwrap()
        .insert("/anna/games/archive/HEAD.tar.gz".into(), race(OLD, "Race"));
    let base = start_at(false, &site);
    let session = login(&base, "anna", PASSWORD);
    let (hall, foyer) = (Captain::new(), Captain::new());
    assert_eq!(install(&base, &session, "hall", &hall), 303);
    assert_eq!(install(&base, &session, "foyer", &foyer), 303);
    let games_url = format!("{base}/admin/games");
    // Nobody but admins.
    assert_eq!(get(&games_url, None).status, 403);
    assert_eq!(
        post(&games_url, None, "reference=anna%2Fgames%2Frace").status,
        403
    );
    assert!(
        get(&format!("{base}/admin"), Some(&session))
            .body
            .contains("/admin/games")
    );
    // One pinned, one following.
    let enter = |reference: &str, mode: &str| {
        let form = format!(
            "reference={}&mode={mode}",
            reference.replace('/', "%2F").replace('@', "%40")
        );
        post(&games_url, Some(&session), &form)
    };
    let pinned = enter("anna/games/race@main", "pin");
    assert_eq!(pinned.status, 303, "{}", pinned.body);
    assert_eq!(enter("anna/games/idle", "follow").status, 303);
    let page = get(&games_url, Some(&session)).body;
    for shown in [
        "<b>Race</b>",
        "anna/games/race@main",
        "0123456",
        "2 to 4 players",
        "pinned",
        "<b>Idle</b>",
        // Without authors, the owner of its repository.
        "<small>by anna</small>",
        "follows its branch",
        "1 player",
        // What the games say of themselves (ADR 35).
        "Race round the buoys.",
        "by Anna, Bo",
        "<summary>How to play</summary>",
        "Steer.\nFire.",
        "<dt>Version</dt><dd>1.1</dd>",
        // In the row, small.
        "width=\"32\" height=\"32\"",
        "<span class=\"icon none small\">",
    ] {
        assert!(page.contains(shown), "{shown} in {page}");
    }
    // Only the game that gives a version shows one.
    assert_eq!(page.matches("<dt>Version</dt>").count(), 1);
    // What does not do, and says why.
    for (reference, mode, says) in [
        (
            "anna/games/race@main",
            "pin",
            "there is an entry for anna/games/race@main already",
        ),
        ("anna/../race", "pin", "not a repository name"),
        (
            "anna/games/race@0123456789abcdef0123456789abcdef01234567",
            "follow",
            "enter it pinned",
        ),
        ("anna/nothing@main", "pin", "does not load"),
        ("anna/games/none@main", "pin", "no pixelgischt.toml"),
    ] {
        let refused = enter(reference, mode);
        assert_eq!(refused.status, 400, "{reference}");
        assert!(
            refused.body.contains(&says.replace('/', "&#47;")) || refused.body.contains(says),
            "{says} in {}",
            refused.body
        );
    }
    // The captain gets them; nobody else.
    let hall = hall.log_in(&base);
    let foyer = foyer.log_in(&base);
    let list = listed(&base, &hall);
    assert_eq!(
        list["games"][0]["reference"],
        format!("anna/games/race@{OLD}")
    );
    assert_eq!(list["games"][0]["name"], "Race");
    assert_eq!(list["games"][0]["players"], serde_json::json!([2, 4]));
    assert_eq!(list["games"][1]["reference"], "anna/games/idle");
    assert!(list["figurehead"].is_null());
    let status = agent()
        .get(format!("{base}/api/games"))
        .call()
        .unwrap()
        .status()
        .as_u16();
    assert_eq!(status, 403);
    // The ids, from the page's forms.
    let ids: Vec<String> = page
        .match_indices("/admin/games/")
        .map(|(i, _)| page[i + 13..].split('/').next().unwrap().to_string())
        .collect();
    let (race_id, idle_id) = (ids[0].clone(), ids.last().unwrap().clone());
    assert_ne!(race_id, idle_id);
    // The icons, for admins only; none for a game without.
    let race_icon = format!("{base}/admin/games/{race_id}/icon");
    assert!(page.contains(&format!("src=\"/admin/games/{race_id}/icon\"")));
    let mut response = agent()
        .get(&race_icon)
        .header("Cookie", &format!("harbour_session={session}"))
        .call()
        .unwrap();
    assert_eq!(response.headers().get("Content-Type").unwrap(), "image/png");
    assert_eq!(response.body_mut().read_to_vec().unwrap(), icon(16));
    assert_eq!(get(&race_icon, None).status, 403);
    assert_eq!(
        get(
            &format!("{base}/admin/games/{idle_id}/icon"),
            Some(&session)
        )
        .status,
        404
    );
    // The pinned entry moves on only when asked.
    archives.lock().unwrap().insert(
        "/anna/games/archive/main.tar.gz".into(),
        race(NEW, "Race 2"),
    );
    assert_eq!(
        listed(&base, &hall)["games"][0]["reference"],
        format!("anna/games/race@{OLD}")
    );
    let moved = post(
        &format!("{base}/admin/games/{race_id}/load"),
        Some(&session),
        "",
    );
    assert_eq!(moved.status, 303, "{}", moved.body);
    let list = listed(&base, &hall);
    assert_eq!(
        list["games"][0]["reference"],
        format!("anna/games/race@{NEW}")
    );
    assert_eq!(list["games"][0]["name"], "Race 2");
    assert!(
        get(&games_url, Some(&session))
            .body
            .contains("Race 2 round the buoys.")
    );
    // Hidden from the offer, still the figurehead of hall.
    assert_eq!(
        post(
            &format!("{base}/admin/games/{idle_id}/hidden"),
            Some(&session),
            "hidden=yes"
        )
        .status,
        303
    );
    let figurehead = post(
        &format!("{base}/admin/installations/hall/figurehead"),
        Some(&session),
        &format!("game={idle_id}"),
    );
    assert_eq!(figurehead.status, 303);
    let installation = get(&format!("{base}/admin/installations/hall"), Some(&session)).body;
    assert!(
        installation.contains(&format!(
            "<option value=\"{idle_id}\" selected>Idle (hidden)</option>"
        )),
        "{installation}"
    );
    let version = list["version"].clone();
    let list = listed(&base, &hall);
    assert_eq!(list["games"].as_array().unwrap().len(), 1);
    assert_eq!(list["figurehead"]["reference"], "anna/games/idle");
    assert_ne!(list["version"], version);
    assert!(listed(&base, &foyer)["figurehead"].is_null());
    assert_eq!(
        post(
            &format!("{base}/admin/installations/hall/figurehead"),
            Some(&session),
            "game=9999"
        )
        .status,
        404
    );
    assert_eq!(
        post(
            &format!("{base}/admin/installations/cellar/figurehead"),
            Some(&session),
            "game="
        )
        .status,
        404
    );
    // Shown again; removed, and no figurehead with it.
    assert_eq!(
        post(
            &format!("{base}/admin/games/{idle_id}/hidden"),
            Some(&session),
            "hidden=no"
        )
        .status,
        303
    );
    assert_eq!(listed(&base, &hall)["games"].as_array().unwrap().len(), 2);
    assert_eq!(
        post(
            &format!("{base}/admin/games/{idle_id}/remove"),
            Some(&session),
            ""
        )
        .status,
        303
    );
    let list = listed(&base, &hall);
    assert_eq!(list["games"].as_array().unwrap().len(), 1);
    assert!(list["figurehead"].is_null());
    assert_eq!(
        post(
            &format!("{base}/admin/games/{idle_id}/remove"),
            Some(&session),
            ""
        )
        .status,
        404
    );
    assert_eq!(
        post(
            &format!("{base}/admin/games/{idle_id}/load"),
            Some(&session),
            ""
        )
        .status,
        404
    );
}

#[test]
fn admins_change_games_in_place_and_order_them() {
    let (site, archives) = github();
    for path in ["main", "dev"] {
        archives.lock().unwrap().insert(
            format!("/anna/games/archive/{path}.tar.gz"),
            race(OLD, "Race"),
        );
    }
    let base = start_at(false, &site);
    let session = login(&base, "anna", PASSWORD);
    let hall = Captain::new();
    assert_eq!(install(&base, &session, "hall", &hall), 303);
    let games_url = format!("{base}/admin/games");
    let form = |reference: &str, mode: &str| {
        format!(
            "reference={}&mode={mode}",
            reference.replace('/', "%2F").replace('@', "%40")
        )
    };
    for reference in ["anna/games/race@main", "anna/games/idle@main"] {
        assert_eq!(
            post(&games_url, Some(&session), &form(reference, "pin")).status,
            303
        );
    }
    let token = hall.log_in(&base);
    let names = || {
        listed(&base, &token)["games"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| g["name"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(), ["Race", "Idle"]);
    let page = get(&games_url, Some(&session)).body;
    let id_of = |page: &str, name: &str| -> String {
        let at = page.find(&format!("<b>{name}</b>")).unwrap();
        let before = &page[..at];
        let from = before.rfind("id=\"game-").unwrap() + 9;
        before[from..].split('"').next().unwrap().to_string()
    };
    let (race, idle) = (id_of(&page, "Race"), id_of(&page, "Idle"));
    // The first has no Up, the last no Down.
    assert!(!page.contains(&format!("/admin/games/{race}/up")), "{page}");
    assert!(
        page.contains(&format!("/admin/games/{race}/down")),
        "{page}"
    );
    assert!(page.contains(&format!("/admin/games/{idle}/up")), "{page}");
    assert!(
        !page.contains(&format!("/admin/games/{idle}/down")),
        "{page}"
    );
    // Idle up: the captain gets it first.
    let version = listed(&base, &token)["version"].clone();
    let up = post(&format!("{games_url}/{idle}/up"), Some(&session), "");
    assert_eq!(up.status, 303);
    assert_eq!(
        up.location.as_deref(),
        Some(format!("/admin/games#game-{idle}").as_str())
    );
    assert_eq!(names(), ["Idle", "Race"]);
    assert_ne!(listed(&base, &token)["version"], version);
    assert_eq!(
        post(&format!("{games_url}/{race}/up"), Some(&session), "").status,
        303
    );
    assert_eq!(names(), ["Race", "Idle"]);
    assert_eq!(
        post(&format!("{games_url}/99/up"), Some(&session), "").status,
        404
    );
    // Changed in place: to another branch, following.
    let changed = post(
        &format!("{games_url}/{race}"),
        Some(&session),
        &form("anna/games/race@dev", "follow"),
    );
    assert_eq!(changed.status, 303, "{}", changed.body);
    let list = listed(&base, &token);
    assert_eq!(list["games"][0]["reference"], "anna/games/race@dev");
    assert_eq!(names(), ["Race", "Idle"]);
    let page = get(&games_url, Some(&session)).body;
    assert!(page.contains("follows its branch"), "{page}");
    // What does not load leaves it as it was, the form open with what
    // was entered.
    let refused = post(
        &format!("{games_url}/{race}"),
        Some(&session),
        &form("anna/nothing@main", "pin"),
    );
    assert_eq!(refused.status, 400);
    assert!(refused.body.contains("does not load"), "{}", refused.body);
    assert!(
        refused.body.contains(r#"value="anna/nothing@main""#)
            || refused.body.contains(r#"value="anna&#47;nothing@main""#),
        "{}",
        refused.body
    );
    assert!(
        refused.body.contains("<details class=\"game\" open>"),
        "{}",
        refused.body
    );
    assert_eq!(
        listed(&base, &token)["games"][0]["reference"],
        "anna/games/race@dev"
    );
    // Nor another entry's reference.
    let taken = post(
        &format!("{games_url}/{race}"),
        Some(&session),
        &form("anna/games/idle@main", "pin"),
    );
    assert_eq!(taken.status, 400);
    assert!(taken.body.contains("already"), "{}", taken.body);
    assert_eq!(
        post(
            &format!("{games_url}/99"),
            Some(&session),
            &form("anna/games/race@main", "pin")
        )
        .status,
        404
    );
    // Not without a session.
    assert_eq!(
        post(&format!("{games_url}/{race}/down"), None, "").status,
        403
    );
    assert_eq!(post(&format!("{games_url}/{race}"), None, "").status, 403);
}

#[test]
fn admins_allow_own_games_and_block_sources() {
    let base = start();
    let session = login(&base, "anna", PASSWORD);
    let hall = Captain::new();
    assert_eq!(install(&base, &session, "hall", &hall), 303);
    let token = hall.log_in(&base);
    let own_url = format!("{base}/admin/installations/hall/own");
    let block_url = format!("{base}/admin/blocked");
    // Nobody but admins.
    assert_eq!(post(&own_url, None, "own=yes").status, 403);
    assert_eq!(post(&block_url, None, "source=anna").status, 403);
    // Off at first.
    assert_eq!(listed(&base, &token)["own"], false);
    let page = get(&format!("{base}/admin/installations/hall"), Some(&session)).body;
    assert!(
        page.contains("Players play only the games on offer."),
        "{page}"
    );
    assert_eq!(post(&own_url, Some(&session), "own=yes").status, 303);
    assert_eq!(listed(&base, &token)["own"], true);
    let page = get(&format!("{base}/admin/installations/hall"), Some(&session)).body;
    assert!(page.contains("Players may bring their own games"), "{page}");
    assert_eq!(
        post(
            &format!("{base}/admin/installations/cellar/own"),
            Some(&session),
            "own=yes"
        )
        .status,
        404
    );
    // Blocked, as the captain gets them.
    assert_eq!(post(&block_url, Some(&session), "source=Bo").status, 303);
    assert_eq!(
        post(&block_url, Some(&session), "source=anna%2Frace").status,
        303
    );
    assert_eq!(
        listed(&base, &token)["blocked"],
        serde_json::json!(["anna/race", "bo"])
    );
    let games = get(&format!("{base}/admin/games"), Some(&session)).body;
    assert!(
        games.contains("<code>bo</code> <small>by anna</small>"),
        "{games}"
    );
    // What does not do, and says why.
    for (form, says) in [
        ("source=bo", "bo is blocked already"),
        ("source=an+na", "is not a GitHub owner"),
        ("source=anna%2F..", "not a repository name"),
    ] {
        let refused = post(&block_url, Some(&session), form);
        assert_eq!(refused.status, 400, "{form}");
        assert!(refused.body.contains(says), "{says} in {}", refused.body);
    }
    // Unblocked.
    let id = games
        .split("action=\"/admin/blocked/")
        .nth(1)
        .and_then(|rest| rest.split('/').next())
        .expect("a form to unblock");
    let unblock = format!("{base}/admin/blocked/{id}/remove");
    assert_eq!(post(&unblock, Some(&session), "").status, 303);
    assert_eq!(post(&unblock, Some(&session), "").status, 404);
    assert_eq!(
        listed(&base, &token)["blocked"].as_array().unwrap().len(),
        1
    );
    // Forbidden again.
    assert_eq!(post(&own_url, Some(&session), "own=no").status, 303);
    assert_eq!(listed(&base, &token)["own"], false);
}

#[test]
fn admins_allow_dev_routes_for_the_whole_harbour() {
    let base = start();
    let session = login(&base, "anna", PASSWORD);
    let dev_url = format!("{base}/admin/dev");
    let open = || agent().post(&format!("{base}/api/dev")).send("").unwrap();
    // Nobody but admins.
    assert_eq!(post(&dev_url, None, "dev=yes").status, 403);
    // Off at first.
    let page = get(&format!("{base}/admin"), Some(&session)).body;
    assert!(
        page.contains("cannot play their games in development"),
        "{page}"
    );
    assert_eq!(open().status().as_u16(), 403);
    let allowed = post(&dev_url, Some(&session), "dev=yes");
    assert_eq!(allowed.status, 303);
    assert_eq!(allowed.location.as_deref(), Some("/admin"));
    let mut opened = open();
    assert_eq!(opened.status().as_u16(), 200);
    let token =
        serde_json::from_str::<serde_json::Value>(&opened.body_mut().read_to_string().unwrap())
            .unwrap()["token"]
            .as_str()
            .unwrap()
            .to_string();
    let page = get(&format!("{base}/admin"), Some(&session)).body;
    assert!(page.contains("1 open now"), "{page}");
    assert!(page.contains("Forbid them"), "{page}");
    // Forbidden again: the open route closes.
    assert_eq!(post(&dev_url, Some(&session), "dev=no").status, 303);
    assert_eq!(get(&format!("{base}/dev/{token}"), None).status, 404);
    assert_eq!(open().status().as_u16(), 403);
}

/// Posts the statistics of `sailing`, captain version `version`, as the
/// captain with session `token`; the status.
fn post_stats(base: &str, token: &str, sailing: &str, version: &str) -> u16 {
    let stats = format!(
        r#"{{"sailing":"{sailing}","version":"{version}","display":"","game":null,"sailors":[],"totals":[],
        "numbers":{{"scene":0,"rate":0,"reach":null,"sounded":null,"sailors":0,"pixels":0}},"refused":[],"voyages":[],"soundings":[]}}"#
    );
    agent()
        .post(format!("{base}/api/stats"))
        .header("Authorization", &format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .send(&stats)
        .expect("harbour answers")
        .status()
        .as_u16()
}

#[test]
fn admins_see_each_sailing_of_a_captain_with_its_version() {
    let base = start();
    let session = login(&base, "anna", PASSWORD);
    let hall = Captain::new();
    assert_eq!(install(&base, &session, "hall", &hall), 303);
    let page = || get(&format!("{base}/admin/installations/hall"), Some(&session)).body;
    assert!(
        page().contains("No captain has reported yet."),
        "{}",
        page()
    );
    let token = hall.log_in(&base);
    assert_eq!(post_stats(&base, &token, "0123456789abcdef", "0.1.0"), 200);
    // Started again, as an update: a new sailing with the new version.
    thread::sleep(Duration::from_millis(1100));
    assert_eq!(post_stats(&base, &token, "fedcba9876543210", "0.2.0"), 200);
    let shown = page();
    let new = shown
        .find("<code>fedcba9876543210</code>: version 0.2.0, started")
        .expect("the new sailing");
    let old = shown
        .find("<code>0123456789abcdef</code>: version 0.1.0, started")
        .expect("the old sailing");
    // The latest first.
    assert!(new < old, "{shown}");
}

/// The id of the first expedition on an installation's page.
fn expedition_in(page: &str) -> String {
    let at = page.find("/expeditions/").expect("an expedition") + "/expeditions/".len();
    page[at..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect()
}

#[test]
fn admins_keep_expeditions_and_strike_names_from_the_highscore() {
    let base = start();
    let session = login(&base, "anna", PASSWORD);
    let hall = Captain::new();
    assert_eq!(install(&base, &session, "hall", &hall), 303);
    let page = || get(&format!("{base}/admin/installations/hall"), Some(&session)).body;
    assert!(page().contains("No expedition yet."), "{}", page());
    let expeditions = format!("{base}/admin/installations/hall/expeditions");
    let day = "name=Day+1&start=2026-12-01+10%3A00&end=2026-12-02+10%3A00";
    let added = post(&expeditions, Some(&session), day);
    assert_eq!(added.status, 303, "{}", added.body);
    assert_eq!(added.location.as_deref(), Some("/admin/installations/hall"));
    let shown = page();
    assert!(shown.contains("<header>Day 1</header>"), "{shown}");
    assert!(
        shown.contains("2026-12-01 10:00 to 2026-12-02 10:00"),
        "{shown}"
    );
    assert!(shown.contains(r#"value="2026-12-01 10:00""#), "{shown}");
    // Plain text fields, so that no browser shows AM and PM.
    assert!(!shown.contains("datetime-local"), "{shown}");
    assert!(
        shown.contains(r#"placeholder="YYYY-MM-DD HH:MM""#),
        "{shown}"
    );
    let id = expedition_in(&shown);
    // What does not fit comes back with what was entered.
    let again = post(&expeditions, Some(&session), day);
    assert_eq!(again.status, 400);
    assert!(
        again
            .body
            .contains("there is an expedition &#34;Day 1&#34; already"),
        "{}",
        again.body
    );
    let backwards = post(
        &expeditions,
        Some(&session),
        "name=Night&start=2026-12-02T10:00&end=2026-12-01T10:00",
    );
    assert_eq!(backwards.status, 400);
    assert!(
        backwards
            .body
            .contains("an expedition ends after it starts")
    );
    assert!(
        backwards.body.contains(r#"value="Night""#),
        "{}",
        backwards.body
    );
    let garbled = post(
        &expeditions,
        Some(&session),
        "name=Night&start=tomorrow&end=x",
    );
    assert_eq!(garbled.status, 400);
    assert!(
        garbled.body.contains("YYYY-MM-DD HH:MM"),
        "{}",
        garbled.body
    );
    let american = post(
        &expeditions,
        Some(&session),
        "name=Night&start=12%2F02%2F2026+10%3A00+PM&end=2026-12-03+10%3A00",
    );
    assert_eq!(american.status, 400);
    assert!(
        american.body.contains("YYYY-MM-DD HH:MM"),
        "{}",
        american.body
    );
    // Changed, then removed.
    let one = format!("{expeditions}/{id}");
    let changed = post(
        &one,
        Some(&session),
        "name=Opening&start=2026-12-01T09:00&end=2026-12-02+10%3A00",
    );
    assert_eq!(changed.status, 303, "{}", changed.body);
    assert!(page().contains("<header>Opening</header>"));
    assert_eq!(
        post(&format!("{expeditions}/999"), Some(&session), day).status,
        404
    );
    // Strikes, and lifting them.
    let strikes = format!("{base}/admin/installations/hall/strikes");
    assert_eq!(
        post(&strikes, Some(&session), "kind=sailor&name=bo").status,
        303
    );
    assert_eq!(
        post(&strikes, Some(&session), "kind=gang&name=galley").status,
        303
    );
    let bad = post(&strikes, Some(&session), "kind=sailor&name=%3Cb%3E");
    assert_eq!(bad.status, 400);
    assert!(!bad.body.contains("<b>"));
    let shown = page();
    assert!(shown.contains("Sailor <code>bo</code>"), "{shown}");
    assert!(shown.contains("Gang <code>galley</code>"), "{shown}");
    assert_eq!(
        post(
            &format!("{strikes}/lift"),
            Some(&session),
            "kind=sailor&name=bo"
        )
        .status,
        303
    );
    let shown = page();
    assert!(
        !shown.contains("Sailor <code>bo</code>") && shown.contains("Gang <code>galley</code>")
    );
    // The public page has the expedition once a captain reported.
    let token = hall.log_in(&base);
    assert_eq!(post_stats(&base, &token, "0123456789abcdef", "0.1.0"), 200);
    let public = get(&format!("{base}/stats"), None).body;
    assert!(
        public.contains(&format!(r#"<a href="/stats?expedition={id}">Opening</a>"#)),
        "{public}"
    );
    assert!(
        public.contains("<header>Opening, 2026-12-01 09:00 to 2026-12-02 10:00 UTC</header>"),
        "{public}"
    );
    let over = get(&format!("{base}/stats?expedition={id}"), None).body;
    assert!(over.contains("<strong>Opening</strong>"), "{over}");
    assert_eq!(
        get(&format!("{base}/stats?expedition=999"), None).status,
        404
    );
    assert_eq!(
        get(&format!("{base}/api/stats/history?expedition=999"), None).status,
        404
    );
    let json = get(&format!("{base}/api/stats/history?expedition={id}"), None).body;
    assert!(json.contains(r#""over":"expedition""#), "{json}");
    assert_eq!(
        post(&format!("{one}/remove"), Some(&session), "").status,
        303
    );
    assert!(page().contains("No expedition yet."));
    assert_eq!(
        post(&format!("{one}/remove"), Some(&session), "").status,
        404
    );
    // Admins only; no such installation.
    assert_eq!(post(&expeditions, None, day).status, 403);
    assert_eq!(post(&strikes, None, "kind=sailor&name=bo").status, 403);
    let cellar = format!("{base}/admin/installations/cellar/expeditions");
    assert_eq!(post(&cellar, Some(&session), day).status, 404);
}

/// The displays as the captain with session `token` gets them.
fn displays_listed(base: &str, token: &str) -> serde_json::Value {
    let mut response = agent()
        .get(format!("{base}/api/displays"))
        .header("Authorization", &format!("Bearer {token}"))
        .call()
        .expect("harbour answers");
    assert_eq!(response.status().as_u16(), 200);
    serde_json::from_str(&response.body_mut().read_to_string().expect("in the test"))
        .expect("in the test")
}

#[test]
fn a_hidden_display_is_not_on_the_front_page_but_works() {
    let base = start();
    let session = login(&base, "anna", PASSWORD);
    let hall = Captain::new();
    assert_eq!(install(&base, &session, "hall", &hall), 303);
    assert_eq!(add_display(&base, &session, "hall", "foyer"), 303);
    assert_eq!(add_display(&base, &session, "hall", "attic"), 303);
    let token = hall.log_in(&base);
    let listed = displays_listed(&base, &token);
    let index = || get(&format!("{base}/"), None).body;
    assert!(index().contains("href=\"/d/attic\""), "{}", index());
    let page = || get(&format!("{base}/admin/displays/attic"), Some(&session)).body;
    assert!(page().contains("Hide from the front page"), "{}", page());
    let hide = |hidden: &str| {
        post(
            &format!("{base}/admin/displays/attic/hidden"),
            Some(&session),
            &format!("hidden={hidden}"),
        )
    };
    let hidden = hide("yes");
    assert_eq!(hidden.status, 303, "{}", hidden.body);
    assert_eq!(hidden.location.as_deref(), Some("/admin/displays/attic"));
    // Gone from the front page, the other one still there.
    assert!(!index().contains("/d/attic"), "{}", index());
    assert!(index().contains("href=\"/d/foyer\""), "{}", index());
    // Its page, its players' info and the captain's list stay.
    assert_eq!(get(&format!("{base}/d/attic"), None).status, 200);
    assert_eq!(get(&format!("{base}/api/display/attic"), None).status, 200);
    assert_eq!(displays_listed(&base, &token), listed);
    // The office says so.
    assert!(page().contains("Show on the front page"), "{}", page());
    let installation = get(&format!("{base}/admin/installations/hall"), Some(&session)).body;
    assert!(
        installation.contains("hidden from the front page"),
        "{installation}"
    );
    // Shown again.
    assert_eq!(hide("no").status, 303);
    assert!(index().contains("href=\"/d/attic\""), "{}", index());
    assert_eq!(
        post(
            &format!("{base}/admin/displays/cellar/hidden"),
            Some(&session),
            "hidden=yes"
        )
        .status,
        404
    );
}

#[test]
fn admins_set_the_join_codes_which_the_captain_gets_with_its_displays() {
    let base = start();
    let session = login(&base, "anna", PASSWORD);
    let hall = Captain::new();
    assert_eq!(install(&base, &session, "hall", &hall), 303);
    assert_eq!(add_display(&base, &session, "hall", "main"), 303);
    let token = hall.log_in(&base);
    let before = displays_listed(&base, &token);
    assert_eq!(before["join"]["template"], "");
    assert_eq!(before["join"]["rotate"], 60);
    // No template: no codes shown, the usual turn in the form.
    let page = get(&format!("{base}/admin/installations/hall"), Some(&session)).body;
    assert!(
        page.contains("name=\"rotate\" type=\"number\" min=\"0\" max=\"3600\" value=\"60\""),
        "{page}"
    );
    assert!(!page.contains("Join code of"), "{page}");
    let set = |form: &str| {
        post(
            &format!("{base}/admin/installations/hall/join"),
            Some(&session),
            form,
        )
    };
    let template = "https://qr.example/render.png?content={url}&text={display}&width={width}";
    let encoded = template
        .replace(':', "%3A")
        .replace('/', "%2F")
        .replace('?', "%3F")
        .replace('{', "%7B")
        .replace('}', "%7D")
        .replace('=', "%3D")
        .replace('&', "%26");
    let done = set(&format!("template={encoded}&rotate=30"));
    assert_eq!(done.status, 303, "{}", done.body);
    assert_eq!(done.location.as_deref(), Some("/admin/installations/hall"));
    // The captain gets them, under a new version.
    let after = displays_listed(&base, &token);
    assert_eq!(after["join"]["template"], template);
    assert_eq!(after["join"]["rotate"], 30);
    assert_ne!(after["version"], before["version"]);
    // The office shows each display's code, as the generator draws it.
    let page = get(&format!("{base}/admin/installations/hall"), Some(&session)).body;
    let image = format!(
        "src=\"https://qr.example/render.png?content={}%2Fd%2Fmain&#38;text=main&#38;width=128\"",
        base.replace(':', "%3A").replace('/', "%2F")
    );
    assert!(page.contains(&image), "{image} not in {page}");
    assert!(page.contains("alt=\"Join code of Hall\""), "{page}");
    // What does not fit is shown with what was entered, and nothing changes.
    for (form, says) in [
        (
            "template=http%3A%2F%2Fqr.example%2F%7Burl%7D&rotate=30",
            "not an https address",
        ),
        (
            "template=https%3A%2F%2Fqr.example%2F%7Bname%7D&rotate=30",
            "braces",
        ),
        ("template=&rotate=3601", "at most 3600 seconds"),
        ("template=&rotate=soon", "whole number of seconds"),
    ] {
        let refused = set(form);
        assert_eq!(refused.status, 400, "{form}");
        assert!(refused.body.contains(says), "{form}: {}", refused.body);
        assert!(refused.body.contains("aria-invalid=\"true\""), "{form}");
    }
    let refused = set("template=&rotate=soon");
    assert!(refused.body.contains("value=\"soon\""), "{}", refused.body);
    assert_eq!(displays_listed(&base, &token)["join"], after["join"]);
    // None, and no turns.
    assert_eq!(set("template=&rotate=0").status, 303);
    let off = displays_listed(&base, &token);
    assert_eq!(off["join"]["template"], "");
    assert_eq!(off["join"]["rotate"], 0);
    // Without a session, or for no installation: nothing.
    assert_eq!(
        post(
            &format!("{base}/admin/installations/hall/join"),
            None,
            "template=&rotate=5"
        )
        .status,
        403
    );
    assert_eq!(displays_listed(&base, &token)["join"]["rotate"], 0);
    assert_eq!(
        post(
            &format!("{base}/admin/installations/cellar/join"),
            Some(&session),
            "template=&rotate=5"
        )
        .status,
        404
    );
}
