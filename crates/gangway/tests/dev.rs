//! A captain in dev mode (ADR 42): the dock opens a dev route on harbour,
//! fetches its phones' offers at the captain's display, answers them with
//! the route's secret, opens another when harbour no longer has it, and
//! closes it as the captain ends.

use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use gangway::dock::{Dock, DockError, Versions};
use harbour::{Harbour, Limits, Settings, Timing};
use ureq::Agent;

fn serve() -> (String, Arc<Harbour>) {
    let server = TcpListener::bind("127.0.0.1:0").expect("a free port");
    let base = format!("http://{}", server.local_addr().expect("an address"));
    let harbour = Harbour::single(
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
        &[7; 32],
    );
    {
        let harbour = Arc::clone(&harbour);
        thread::spawn(move || harbour::serve(server, &harbour));
    }
    (base, harbour)
}

/// A dock in dev mode, and the pages it said it opened.
fn dock(base: &str) -> (Dock, Arc<Mutex<Vec<String>>>) {
    let pages = Arc::new(Mutex::new(Vec::new()));
    let told = Arc::clone(&pages);
    let dock = Dock::dev(base, "drydock", move |page| {
        told.lock().expect("the pages").push(page.to_string());
    })
    .expect("a dock in dev mode");
    (dock, pages)
}

fn agent() -> Agent {
    Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into()
}

/// A phone's offer at `page`: what harbour answers.
fn phone(page: &str) -> thread::JoinHandle<(u16, String)> {
    let url = page.replacen("/dev/", "/api/dev/", 1) + "/offer";
    thread::spawn(move || {
        let mut response = agent()
            .post(&url)
            .send(r#"{"sdp":"offer"}"#)
            .expect("harbour answers");
        (
            response.status().as_u16(),
            response.body_mut().read_to_string().unwrap_or_default(),
        )
    })
}

#[test]
fn the_dock_opens_a_route_only_where_harbour_allows_them() {
    let (base, harbour) = serve();
    let (dock, pages) = dock(&base);
    assert!(dock.dev_mode());
    let refused = dock.open_route().unwrap_err().to_string();
    assert!(refused.contains("allows no dev routes"), "{refused}");
    assert!(dock.next(&Versions::default()).is_err());
    assert!(pages.lock().unwrap().is_empty());
    harbour.allow_dev_routes(true).unwrap();
    let page = dock.open_route().unwrap();
    assert!(page.starts_with(&format!("{base}/dev/")), "{page}");
    assert_eq!(*pages.lock().unwrap(), std::slice::from_ref(&page));
    // Nothing waits: no offer, and the lists are its own.
    assert_eq!(
        dock.next(&Versions::default()).unwrap(),
        (None, Versions::default())
    );
}

#[test]
fn a_phones_offer_comes_at_the_captains_display_and_its_answer_goes_back() {
    let (base, harbour) = serve();
    harbour.allow_dev_routes(true).unwrap();
    let (dock, pages) = dock(&base);
    // Opened when first needed.
    assert_eq!(dock.next(&Versions::default()).unwrap().0, None);
    let page = pages.lock().unwrap()[0].clone();
    let waiting = phone(&page);
    let offer = loop {
        if let (Some(offer), _) = dock.next(&Versions::default()).unwrap() {
            break offer;
        }
    };
    assert_eq!(
        (offer.sdp.as_str(), offer.display.as_str()),
        ("offer", "drydock")
    );
    assert!(dock.answer(&offer.id, "answer").unwrap());
    let (status, body) = waiting.join().unwrap();
    assert_eq!(status, 200);
    assert!(body.contains("\"answer\""), "{body}");
    // Once only.
    assert!(!dock.answer(&offer.id, "again").unwrap());
    // What only installations have.
    assert_eq!(dock.operator("ticket").unwrap(), None);
    assert!(dock.announce("127.0.0.1:1339").is_ok());
    assert!(!dock.stats(&Default::default()).unwrap());
    assert!(matches!(dock.log_in(), Err(DockError::Plain(_))));
}

#[test]
fn a_route_harbour_lost_is_opened_anew_and_closed_at_the_end() {
    let (base, harbour) = serve();
    harbour.allow_dev_routes(true).unwrap();
    let (dock, pages) = dock(&base);
    let first = dock.open_route().unwrap();
    // Forbidden and allowed again: the route is gone.
    harbour.allow_dev_routes(false).unwrap();
    harbour.allow_dev_routes(true).unwrap();
    let lost = dock.next(&Versions::default()).unwrap_err().to_string();
    assert!(lost.contains("opening another"), "{lost}");
    assert_eq!(dock.next(&Versions::default()).unwrap().0, None);
    let second = pages.lock().unwrap()[1].clone();
    assert_ne!(first, second);
    assert_eq!(harbour.dev_routes(), (true, 1));
    dock.close_route().unwrap();
    assert_eq!(harbour.dev_routes(), (true, 0));
    // Nothing more to close.
    dock.close_route().unwrap();
}
