//! Where the captain is (ADR 29): the address sailors reach it at, which it
//! tells harbour, and the address the phones send to. Given on the command
//! line, or found from the route to harbour, IPv6 first; looked at again
//! now and then, and told anew when it changed.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use gangway::dock::Dock;

/// How often the captain looks where it is.
pub const LOOK: Duration = Duration::from_secs(10);

/// How often it tells harbour, even when nothing changed: harbour keeps it
/// only while it runs.
pub const TELL: Duration = Duration::from_secs(60);

/// What was given on the command line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Given {
    /// Where sailors reach the captain, `HOST:PORT`.
    pub sailors: Option<String>,
    /// Where phones reach it.
    pub phones: Option<IpAddr>,
}

/// Where the captain is, as found last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub sailors: String,
    pub phones: IpAddr,
}

/// Whether `ip` is link-local, which other hosts reach only on the same
/// link, and only with the interface named.
pub fn link_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_link_local(),
        IpAddr::V6(v6) => v6.is_unicast_link_local(),
    }
}

/// The local address of the route to `harbour` (`HOST:PORT`): to its IPv6
/// addresses first, then IPv4; link-local ones left out. No packet goes
/// out: a UDP socket only picks the route.
pub fn route_to(harbour: &str) -> Result<IpAddr, String> {
    let mut targets: Vec<SocketAddr> = harbour
        .to_socket_addrs()
        .map_err(|e| format!("resolving {harbour}: {e}"))?
        .collect();
    targets.sort_by_key(|t| t.is_ipv4());
    let mut failed = Vec::new();
    for target in targets {
        let any: IpAddr = if target.is_ipv6() {
            Ipv6Addr::UNSPECIFIED.into()
        } else {
            Ipv4Addr::UNSPECIFIED.into()
        };
        let local = UdpSocket::bind((any, 0))
            .and_then(|socket| socket.connect(target).map(|()| socket))
            .and_then(|socket| socket.local_addr());
        match local {
            Ok(local) if !link_local(local.ip()) && !local.ip().is_unspecified() => {
                return Ok(local.ip());
            }
            Ok(local) => failed.push(format!("{target}: from {}", local.ip())),
            Err(e) => failed.push(format!("{target}: {e}")),
        }
    }
    Err(format!("no route to {harbour}: {}", failed.join("; ")))
}

/// The host and port of `url`, for [`route_to`].
pub fn harbour_address(url: &str) -> Option<String> {
    let host = pixelgischt::login::host_of(url)?;
    let https = url.to_ascii_lowercase().starts_with("https:");
    let has_port = match host.rsplit_once(':') {
        Some((before, _)) => before.ends_with(']') || !before.contains(':'),
        None => false,
    };
    Some(if has_port {
        host
    } else if https {
        format!("{host}:443")
    } else {
        format!("{host}:80")
    })
}

/// Where the captain is: `given` where given, otherwise the address of the
/// route to `harbour` with the port `port` for sailors, and the host of the
/// sailors' address for phones.
pub fn find(given: &Given, harbour: &str, port: u16) -> Result<Found, String> {
    let sailors = match &given.sailors {
        Some(sailors) => sailors.clone(),
        None => SocketAddr::new(route_to(harbour)?, port).to_string(),
    };
    let phones = match given.phones {
        Some(phones) => phones,
        None => host_ip(&sailors)?,
    };
    Ok(Found { sailors, phones })
}

/// The IP address of the host in `HOST:PORT`, resolved if it is a name:
/// the first that is not link-local.
fn host_ip(address: &str) -> Result<IpAddr, String> {
    let resolved = address
        .to_socket_addrs()
        .map_err(|e| format!("resolving {address}: {e}"))?;
    let mut ips: Vec<IpAddr> = resolved.map(|a| a.ip()).collect();
    ips.sort_by_key(|ip| ip.is_ipv4());
    ips.into_iter()
        .find(|ip| !link_local(*ip))
        .ok_or_else(|| format!("{address} has no address that is not link-local"))
}

/// Where the captain is, shared: the dock asks for the phones' address.
#[derive(Debug, Default)]
pub struct Position {
    found: Mutex<Option<Found>>,
}

impl Position {
    pub fn new() -> Position {
        Position::default()
    }

    fn lock(&self) -> MutexGuard<'_, Option<Found>> {
        self.found.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Where the captain is, if found yet.
    pub fn found(&self) -> Option<Found> {
        self.lock().clone()
    }

    /// The address the phones send to, if found yet.
    pub fn phones(&self) -> Option<IpAddr> {
        self.lock().as_ref().map(|f| f.phones)
    }

    /// Takes `found`; whether it changed.
    pub fn set(&self, found: Found) -> bool {
        let mut known = self.lock();
        let changed = known.as_ref() != Some(&found);
        *known = Some(found);
        changed
    }
}

/// Whether a captain listening for sailors at `listen` takes them at
/// `sailors`: when it listens on all addresses, or on that one. A name
/// counts as taking them.
pub fn listens_at(listen: &str, sailors: &str) -> bool {
    let (Ok(listen), Ok(sailors)) = (listen.parse::<SocketAddr>(), sailors.parse::<SocketAddr>())
    else {
        return true;
    };
    listen.port() == sailors.port() && (listen.ip().is_unspecified() || listen.ip() == sailors.ip())
}

/// Looks where the captain is every [`LOOK`], with `look`, and tells harbour
/// through `dock` when it changed, and at least every [`TELL`]; until
/// `stop` is set. Says what it finds, and what fails, when that changes;
/// warns when the captain, listening at `listen`, does not take sailors
/// where they are sent.
pub fn keep(
    position: &Position,
    look: &dyn Fn() -> Result<Found, String>,
    listen: &str,
    dock: &Dock,
    stop: &AtomicBool,
) {
    let mut said = String::new();
    let mut told: Option<(String, Instant)> = None;
    while !stop.load(Ordering::Relaxed) {
        let news = match look() {
            Ok(found) => {
                position.set(found.clone());
                let due = told
                    .as_ref()
                    .is_none_or(|(address, at)| *address != found.sailors || at.elapsed() >= TELL);
                if due {
                    match dock.announce(&found.sailors) {
                        Ok(()) => told = Some((found.sailors.clone(), Instant::now())),
                        Err(e) => eprintln!("captain: telling harbour where sailors reach us: {e}"),
                    }
                }
                let warning = if listens_at(listen, &found.sailors) {
                    String::new()
                } else {
                    format!("; but we take sailors at {listen} only: give --listen")
                };
                format!(
                    "captain: sailors reach us at {}, phones at {}{warning}",
                    found.sailors, found.phones
                )
            }
            Err(e) => format!("captain: where are we? {e}"),
        };
        if news != said {
            println!("{news}");
            said = news;
        }
        let slept = Instant::now();
        while slept.elapsed() < LOOK && !stop.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_route_to_a_local_harbour_is_local() {
        assert_eq!(route_to("127.0.0.1:80"), Ok(IpAddr::from([127, 0, 0, 1])));
        assert_eq!(route_to("[::1]:80"), Ok(IpAddr::from(Ipv6Addr::LOCALHOST)));
        assert!(route_to("nowhere.invalid:80").is_err());
    }

    #[test]
    fn link_local_addresses_are_told_apart() {
        for ip in ["169.254.1.2", "fe80::1"] {
            assert!(link_local(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["10.0.0.1", "fd00::1", "2001:db8::1", "127.0.0.1"] {
            assert!(!link_local(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn harbours_address_has_its_port() {
        let cases = [
            ("https://harbour.example.org", "harbour.example.org:443"),
            ("http://harbour.example.org/", "harbour.example.org:80"),
            ("http://127.0.0.1:8787", "127.0.0.1:8787"),
            ("https://[2001:db8::1]", "[2001:db8::1]:443"),
            ("http://[::1]:8787", "[::1]:8787"),
        ];
        for (url, address) in cases {
            assert_eq!(harbour_address(url).as_deref(), Some(address), "{url}");
        }
        assert_eq!(harbour_address("ftp://x"), None);
    }

    #[test]
    fn found_from_the_route_or_given() {
        let found = find(&Given::default(), "127.0.0.1:80", 1339).unwrap();
        assert_eq!(found.sailors, "127.0.0.1:1339");
        assert_eq!(found.phones, IpAddr::from([127, 0, 0, 1]));
        let found = find(&Given::default(), "[::1]:80", 1339).unwrap();
        assert_eq!(found.sailors, "[::1]:1339");
        // The phones' address follows a given address for sailors.
        let sailors = Given {
            sailors: Some("[fd00::5]:2000".into()),
            phones: None,
        };
        let found = find(&sailors, "nowhere.invalid:80", 1339).unwrap();
        assert_eq!(found.sailors, "[fd00::5]:2000");
        assert_eq!(found.phones, "fd00::5".parse::<IpAddr>().unwrap());
        let both = Given {
            sailors: Some("localhost:2000".into()),
            phones: Some("10.0.0.7".parse().unwrap()),
        };
        let found = find(&both, "nowhere.invalid:80", 1339).unwrap();
        assert_eq!(found.phones, "10.0.0.7".parse::<IpAddr>().unwrap());
        // Without a route, nothing for sailors.
        assert!(find(&Given::default(), "nowhere.invalid:80", 1339).is_err());
        let link = Given {
            sailors: Some("[fe80::1]:2000".into()),
            phones: None,
        };
        assert!(find(&link, "nowhere.invalid:80", 1339).is_err());
    }

    #[test]
    fn the_captain_listens_where_sailors_are_sent_or_not() {
        assert!(listens_at("[::]:1339", "10.0.0.5:1339"));
        assert!(listens_at("0.0.0.0:1339", "10.0.0.5:1339"));
        assert!(listens_at("10.0.0.5:1339", "10.0.0.5:1339"));
        assert!(!listens_at("127.0.0.1:1339", "10.0.0.5:1339"));
        assert!(!listens_at("[::]:1339", "10.0.0.5:2000"));
        assert!(listens_at("captain.lan:1339", "10.0.0.5:1339"));
    }

    #[test]
    fn the_position_says_when_it_changed() {
        let position = Position::new();
        assert_eq!(position.phones(), None);
        let found = Found {
            sailors: "10.0.0.1:1339".into(),
            phones: "10.0.0.1".parse().unwrap(),
        };
        assert!(position.set(found.clone()));
        assert!(!position.set(found.clone()));
        assert_eq!(position.phones(), Some(found.phones));
        assert!(position.set(Found {
            sailors: "10.0.0.2:1339".into(),
            ..found
        }));
    }
}
