//! An admin's operator ticket (ADR 28): the page gets it from harbour,
//! gangway has harbour redeem it, once.

mod common;

use std::thread;
use std::time::Duration;

use common::TestKey;
use gangway::dock::{Dock, DockError, Signer};
use harbour::admins;
use harbour::db::Database;
use harbour::displays::{self, Fields};
use harbour::installations;
use harbour::{Harbour, Limits, Settings, Timing};
use tiny_http::Server;
use ureq::Agent;

#[test]
fn gangway_redeems_an_admins_ticket_once() {
    let server = Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.server_addr().to_ip().unwrap());
    let db = Database::in_memory().unwrap();
    admins::add(&db, "anna", "correct horse battery").unwrap();
    let key = TestKey::new();
    installations::add(&db, "hall").unwrap();
    installations::register(&db, "hall", &key.public_key()).unwrap();
    let fields = Fields {
        name: "hall".into(),
        address: "10.0.0.5:1337".into(),
        title: "Hall".into(),
        description: String::new(),
    };
    displays::add(&db, "hall", &fields).unwrap();
    let harbour = Harbour::new(
        Settings {
            forwarded: false,
            timing: Timing::default(),
            limits: Limits::default(),
        },
        db,
    )
    .unwrap();
    thread::spawn(move || harbour::serve(server, &harbour));

    // anna logs in on her phone and gets a ticket for display hall.
    let agent: Agent = Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let login = agent
        .post(format!("{base}/admin/login"))
        .header("Content-Type", "application/x-www-form-urlencoded")
        .send("name=anna&password=correct+horse+battery")
        .unwrap();
    let cookie = login.headers()["Set-Cookie"].to_str().unwrap();
    let session = cookie.split(';').next().unwrap().to_string();
    let mut issued = agent
        .post(format!("{base}/admin/ticket?display=hall"))
        .header("Cookie", &session)
        .send("")
        .unwrap();
    assert_eq!(issued.status().as_u16(), 200);
    let body: serde_json::Value =
        serde_json::from_str(&issued.body_mut().read_to_string().unwrap()).unwrap();
    let ticket = body["ticket"].as_str().unwrap();

    let dock = Dock::new(&base, key).unwrap();
    assert_eq!(dock.operator(ticket).unwrap().as_deref(), Some("anna"));
    assert_eq!(dock.operator(ticket).unwrap(), None);
    assert_eq!(dock.operator("made-up").unwrap(), None);
    assert!(matches!(
        Dock::new(&base, TestKey::new()).unwrap().operator(ticket),
        Err(DockError::Refused)
    ));
}
