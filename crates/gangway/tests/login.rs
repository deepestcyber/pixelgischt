//! The dock logs in with the captain's key (ADR 31), and again once
//! harbour takes it: when an admin registers it only after the captain
//! started, or after harbour started anew.

mod common;

use std::net::TcpListener;
use std::path::Path;
use std::thread;
use std::time::Duration;

use common::TestKey;
use gangway::dock::{Dock, DockError, Signer};
use harbour::db::Database;
use harbour::installations;
use harbour::{Harbour, Limits, Settings, Timing};

/// harbour on the database at `path`; its URL.
fn serve(path: &Path) -> String {
    let server = TcpListener::bind("127.0.0.1:0").expect("a free port");
    let base = format!("http://{}", server.local_addr().expect("an address"));
    let harbour = Harbour::new(
        Settings {
            forwarded: false,
            timing: Timing {
                answer: Duration::from_secs(5),
                dock: Duration::from_millis(200),
                ..Timing::default()
            },
            limits: Limits::default(),
            github: harbour::GITHUB.into(),
        },
        Database::open(path).expect("the database"),
    )
    .expect("harbour on the database");
    thread::spawn(move || harbour::serve(server, &harbour));
    base
}

#[test]
fn the_dock_logs_in_once_its_key_is_registered() {
    let path = std::env::temp_dir().join(format!("gangway-login-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&path);
    installations::add(&Database::open(&path).unwrap(), "hall").unwrap();
    let base = serve(&path);
    let key = TestKey::new();
    let public = key.public_key();
    let dock = Dock::new(&base, key).unwrap();
    assert!(matches!(dock.log_in(), Err(DockError::Refused)));
    assert!(matches!(
        dock.stats(&Default::default()),
        Err(DockError::Refused)
    ));
    // Registered on the command line while the captain runs.
    installations::register(&Database::open(&path).unwrap(), "hall", &public).unwrap();
    assert!(dock.log_in().is_ok());
    // A harbour started anew knows no session: the dock logs in again.
    let again = Dock::new(&serve(&path), {
        let key = TestKey::new();
        installations::register(&Database::open(&path).unwrap(), "hall", &key.public_key())
            .unwrap();
        key
    })
    .unwrap();
    assert!(again.next(&gangway::dock::Versions::default()).is_ok());
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn the_dock_takes_harbour_over_https_but_on_this_host() {
    assert!(matches!(
        Dock::new("http://harbour.example.org", TestKey::new()),
        Err(DockError::Plain(_))
    ));
    assert!(Dock::new("https://harbour.example.org", TestKey::new()).is_ok());
    assert!(Dock::new("http://127.0.0.1:8787", TestKey::new()).is_ok());
}
