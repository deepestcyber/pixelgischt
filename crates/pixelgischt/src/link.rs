//! The connection between captain and sailor (ADR 29, 31): TLS 1.3, the
//! sailor taking the captain's certificate only for its pinned key, or plain
//! when the sailor chose it. The captain takes both on one port and tells
//! them apart by their first bytes.
//!
//! One thread reads while others write: a [`Link`] gives
//! [`LinkReader`]s, used one after the other, and any number of
//! [`LinkWriter`]s. The TLS state sits
//! behind a lock that is never held while waiting for the network, so a
//! blocked read does not hold up a write, nor the other way round.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms, aws_lc_rs};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::server::ParsedCertificate;
use rustls::{
    ClientConfig, ClientConnection, Connection, DigitallySignedStruct, ServerConfig,
    ServerConnection, SignatureScheme,
};

use crate::login::{PIN, pin_of, write_pin};

/// The bytes of a read from the network at most.
const CHUNK: usize = 16 * 1024 + 256;

#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error(transparent)]
    Io(io::Error),
    // Not a source: its text is all there is to say, once.
    #[error("TLS: {}", tls_text(.0))]
    Tls(rustls::Error),
    #[error("the connection closed during the TLS handshake")]
    Closed,
}

impl From<io::Error> for LinkError {
    /// What TLS refused comes as an I/O error from the handshake.
    fn from(e: io::Error) -> LinkError {
        match e
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<rustls::Error>())
        {
            Some(tls) => LinkError::Tls(tls.clone()),
            None => LinkError::Io(e),
        }
    }
}

impl From<rustls::Error> for LinkError {
    fn from(e: rustls::Error) -> LinkError {
        LinkError::Tls(e)
    }
}

/// An I/O error of the handshake: the other side closing or resetting the
/// connection, as a captain turning a sailor away does, is
/// [`LinkError::Closed`]; rustls tells it as an unexpected end of file.
fn closed(e: io::Error) -> LinkError {
    match e.kind() {
        io::ErrorKind::UnexpectedEof
        | io::ErrorKind::ConnectionReset
        | io::ErrorKind::ConnectionAborted
        | io::ErrorKind::BrokenPipe => LinkError::Closed,
        _ => LinkError::from(e),
    }
}

/// The captain's certificate has another key than the pin names.
#[derive(Debug, thiserror::Error)]
#[error("the captain's key has the pin {0}, not the one given")]
struct OtherPin(String);

/// What TLS refused, in words: a pin that does not fit as itself, as
/// rustls would show its `Debug`.
fn tls_text(e: &rustls::Error) -> String {
    match e {
        rustls::Error::InvalidCertificate(rustls::CertificateError::Other(other)) => {
            other.to_string()
        }
        e => e.to_string(),
    }
}

/// The captain's side: its certificate and key, for every sailor.
#[derive(Clone, Debug)]
pub struct Captain {
    config: Arc<ServerConfig>,
}

impl Captain {
    /// With the certificate `certificate` (DER) for the key `pkcs8`.
    pub fn new(certificate: Vec<u8>, pkcs8: Vec<u8>) -> Result<Captain, LinkError> {
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(pkcs8));
        let mut config = ServerConfig::builder_with_provider(provider())
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_no_client_auth()
            .with_single_cert(vec![CertificateDer::from(certificate)], key)?;
        // Every connection makes a full handshake; nothing to resume.
        config.send_tls13_tickets = 0;
        Ok(Captain {
            config: Arc::new(config),
        })
    }
}

fn provider() -> Arc<CryptoProvider> {
    Arc::new(aws_lc_rs::default_provider())
}

/// A connection to or from a sailor.
#[derive(Debug)]
pub struct Link {
    socket: TcpStream,
    tls: Option<Arc<Tls>>,
}

#[derive(Debug)]
struct Tls {
    /// Taken before `connection` by whoever sends, so that what is
    /// encrypted goes out in order.
    send: Mutex<()>,
    connection: Mutex<Connection>,
    /// Held by the reader for a whole read.
    received: Mutex<Received>,
}

/// Bytes from the network that TLS did not take yet: `start..end`.
#[derive(Debug)]
struct Received {
    raw: Vec<u8>,
    start: usize,
    end: usize,
    /// The network said the connection ended.
    ended: bool,
}

impl Link {
    /// A plain connection.
    pub fn plain(socket: TcpStream) -> Link {
        Link { socket, tls: None }
    }

    /// The sailor's side: TLS to a captain whose certificate has the key
    /// `pin` names. The socket's timeouts bound the handshake.
    pub fn to_captain(socket: TcpStream, pin: [u8; PIN]) -> Result<Link, LinkError> {
        let verifier = Pinned {
            pin,
            algorithms: provider().signature_verification_algorithms,
        };
        let mut config = ClientConfig::builder_with_provider(provider())
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(verifier))
            .with_no_client_auth();
        config.enable_sni = false;
        let name = ServerName::try_from("captain").expect("a proper name");
        let connection = ClientConnection::new(Arc::new(config), name)?;
        Link::shake(socket, connection.into())
    }

    /// The captain's side: TLS or plain, as the sailor's first bytes say.
    /// The socket's timeouts bound the handshake.
    pub fn from_sailor(socket: TcpStream, captain: &Captain) -> Result<Link, LinkError> {
        if !starts_tls(&socket)? {
            return Ok(Link::plain(socket));
        }
        let connection = ServerConnection::new(Arc::clone(&captain.config))?;
        Link::shake(socket, connection.into())
    }

    fn shake(mut socket: TcpStream, mut connection: Connection) -> Result<Link, LinkError> {
        while connection.is_handshaking() {
            let (read, _) = connection.complete_io(&mut socket).map_err(closed)?;
            if read == 0 && connection.is_handshaking() && !connection.wants_write() {
                return Err(LinkError::Closed);
            }
        }
        // What is left, such as the client's Finished, goes out now.
        while connection.wants_write() {
            connection.write_tls(&mut socket).map_err(closed)?;
        }
        let tls = Tls {
            send: Mutex::new(()),
            connection: Mutex::new(connection),
            received: Mutex::new(Received {
                raw: vec![0; CHUNK],
                start: 0,
                end: 0,
                ended: false,
            }),
        };
        Ok(Link {
            socket,
            tls: Some(Arc::new(tls)),
        })
    }

    /// Whether the connection is TLS.
    pub fn is_tls(&self) -> bool {
        self.tls.is_some()
    }

    /// The socket underneath, for its timeouts and addresses.
    pub fn socket(&self) -> &TcpStream {
        &self.socket
    }

    /// What reads from the connection; one at a time, as each takes what
    /// it reads.
    pub fn reader(&self) -> io::Result<LinkReader> {
        Ok(LinkReader {
            socket: self.socket.try_clone()?,
            tls: self.tls.clone(),
        })
    }

    /// What writes to the connection; as many as needed.
    pub fn writer(&self) -> io::Result<LinkWriter> {
        Ok(LinkWriter {
            socket: self.socket.try_clone()?,
            tls: self.tls.clone(),
        })
    }

    /// Ends the connection both ways, which ends a read waiting on it too.
    /// Says so over TLS first, unless a write is under way.
    pub fn shutdown(&self) {
        if let Some(tls) = &self.tls
            && let Ok(_send) = tls.send.try_lock()
        {
            let mut bytes = Vec::new();
            {
                let mut connection = tls.lock();
                connection.send_close_notify();
                while connection.wants_write() {
                    if connection.write_tls(&mut bytes).is_err() {
                        break;
                    }
                }
            }
            let _ = (&self.socket).write_all(&bytes);
        }
        let _ = self.socket.shutdown(Shutdown::Both);
    }
}

impl Tls {
    fn lock(&self) -> MutexGuard<'_, Connection> {
        self.connection.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Encrypts `plain`, if any, and sends what TLS has to send.
    fn send(&self, socket: &TcpStream, plain: &[u8]) -> io::Result<usize> {
        let _send = self.send.lock().unwrap_or_else(|e| e.into_inner());
        let mut bytes = Vec::new();
        let taken = {
            let mut connection = self.lock();
            let taken = if plain.is_empty() {
                0
            } else {
                connection.writer().write(plain)?
            };
            while connection.wants_write() {
                connection.write_tls(&mut bytes)?;
            }
            taken
        };
        let mut socket = socket;
        socket.write_all(&bytes)?;
        Ok(taken)
    }
}

/// Whether the first bytes on `socket` are a TLS handshake record, which a
/// plain sailor's first frame, a Hello of less than 256 bytes, never is.
fn starts_tls(socket: &TcpStream) -> io::Result<bool> {
    let mut first = [0; 2];
    // The second byte is on its way, a moment at most.
    for _ in 0..1000 {
        match socket.peek(&mut first)? {
            0 => return Ok(false),
            1 if first[0] != 0x16 => return Ok(false),
            1 => std::thread::sleep(std::time::Duration::from_millis(1)),
            _ => return Ok(first == [0x16, 0x03]),
        }
    }
    Ok(true)
}

/// Reads from a [`Link`].
pub struct LinkReader {
    socket: TcpStream,
    tls: Option<Arc<Tls>>,
}

impl Read for LinkReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let Some(tls) = self.tls.clone() else {
            return self.socket.read(out);
        };
        if out.is_empty() {
            return Ok(0);
        }
        let mut received = tls.received.lock().unwrap_or_else(|e| e.into_inner());
        let received = &mut *received;
        loop {
            let mut connection = tls.lock();
            match connection.reader().read(out) {
                Ok(n) => return Ok(n),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                // Closed without saying so: the frames tell whether that
                // cut one off.
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(0),
                Err(e) => return Err(e),
            }
            if received.start == received.end {
                if received.ended {
                    return Ok(0);
                }
                drop(connection);
                received.start = 0;
                received.end = self.socket.read(&mut received.raw)?;
                if received.end == 0 {
                    received.ended = true;
                    let mut connection = tls.lock();
                    connection.read_tls(&mut io::empty())?;
                    let _ = connection.process_new_packets();
                }
                continue;
            }
            let mut fresh = &received.raw[received.start..received.end];
            let before = fresh.len();
            connection.read_tls(&mut fresh)?;
            received.start += before - fresh.len();
            let processed = connection.process_new_packets();
            let answer = connection.wants_write();
            drop(connection);
            if answer {
                // An alert, or an answer to a key update.
                tls.send(&self.socket, &[])?;
            }
            if let Err(e) = processed {
                return Err(io::Error::new(io::ErrorKind::InvalidData, e));
            }
        }
    }
}

/// Writes to a [`Link`]; each write goes out at once.
pub struct LinkWriter {
    socket: TcpStream,
    tls: Option<Arc<Tls>>,
}

impl Write for LinkWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match &self.tls {
            None => self.socket.write(bytes),
            Some(tls) => tls.send(&self.socket, bytes),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}

/// Takes the captain's certificate only for the key whose SHA-256 of its
/// SubjectPublicKeyInfo is `pin`; name and dates do not count, as the
/// certificate is made anew at each start and nobody signs it.
#[derive(Debug)]
struct Pinned {
    pin: [u8; PIN],
    algorithms: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let certificate = ParsedCertificate::try_from(end_entity)?;
        let pin = pin_of(certificate.subject_public_key_info().as_ref());
        if pin == self.pin {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::Other(rustls::OtherError(Arc::new(OtherPin(write_pin(
                    &pin,
                ))))),
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.3 only".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::thread;
    use std::time::Duration;

    use super::*;
    use crate::login::pin;
    use crate::protocol::{Order, Report, read_frame, write_frame};

    /// A captain's side with a fresh Ed25519 key, and its pin.
    fn captain() -> (Captain, [u8; PIN]) {
        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ED25519).unwrap();
        let params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        let certificate = params.self_signed(&key).unwrap();
        let public: [u8; 32] = key.public_key_raw().try_into().unwrap();
        let captain = Captain::new(certificate.der().to_vec(), key.serialize_der()).unwrap();
        (captain, pin(&public))
    }

    /// A connected pair of sockets, the sailor's first.
    fn sockets() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let sailor = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (captain, _) = listener.accept().unwrap();
        for socket in [&sailor, &captain] {
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
        }
        (sailor, captain)
    }

    /// Both sides linked, TLS with `pin` or plain without.
    fn linked(
        pin: Option<[u8; PIN]>,
        captain: &Captain,
    ) -> (Result<Link, LinkError>, Result<Link, LinkError>) {
        let (sailor, socket) = sockets();
        let captain = captain.clone();
        let accepted = thread::spawn(move || Link::from_sailor(socket, &captain));
        let sailor = match pin {
            Some(pin) => Link::to_captain(sailor, pin),
            None => Ok(Link::plain(sailor)),
        };
        (sailor, accepted.join().unwrap())
    }

    #[test]
    fn frames_go_both_ways_at_once_over_tls() {
        let (side, pin) = captain();
        let (sailor, captain) = linked(Some(pin), &side);
        let (sailor, captain) = (sailor.unwrap(), captain.unwrap());
        assert!(sailor.is_tls() && captain.is_tls());
        // The captain sends much more than fits the sockets' buffers while
        // the sailor sends pings, each reading in its own thread.
        let image = vec![0xab; 3 << 20];
        let sent = image.clone();
        let mut out = captain.writer().unwrap();
        let mut heard = captain.reader().unwrap();
        let writing = thread::spawn(move || {
            for _ in 0..4 {
                write_frame(
                    &mut out,
                    &Order::Refused {
                        reason: String::new(),
                    },
                )
                .unwrap();
                crate::protocol::write_raw(&mut out, &sent).unwrap();
            }
        });
        let pings = thread::spawn(move || {
            let mut count = 0;
            while let Some(Report::Ping { sent }) = read_frame::<Report>(&mut heard).unwrap() {
                assert_eq!(sent, count);
                count += 1;
            }
            count
        });
        let mut ping = sailor.writer().unwrap();
        for i in 0..4 {
            // Each round with a reader of its own: nothing read gets lost.
            let mut read = sailor.reader().unwrap();
            write_frame(&mut ping, &Report::Ping { sent: i }).unwrap();
            assert_eq!(
                read_frame::<Order>(&mut read).unwrap(),
                Some(Order::Refused {
                    reason: String::new()
                })
            );
            assert_eq!(
                crate::protocol::read_raw(&mut read).unwrap().unwrap(),
                image
            );
        }
        writing.join().unwrap();
        // Ending the link ends the other side's read cleanly.
        sailor.shutdown();
        assert_eq!(pings.join().unwrap(), 4);
    }

    #[test]
    fn a_sailor_takes_only_the_pinned_key() {
        let (side, pin) = captain();
        let mut other = pin;
        other[0] ^= 1;
        let (sailor, captain) = linked(Some(other), &side);
        let refused = sailor.unwrap_err();
        assert!(matches!(refused, LinkError::Tls(_)), "{refused:?}");
        let refused = refused.to_string();
        assert_eq!(refused.matches("not the one given").count(), 1, "{refused}");
        assert!(refused.contains(&write_pin(&pin)), "{refused}");
        assert!(captain.is_err());
    }

    #[test]
    fn the_captain_takes_plain_sailors_too() {
        let (side, _) = captain();
        let (sailor, socket) = sockets();
        let sailor = Link::plain(sailor);
        // A first frame of 22 bytes starts with 0x16 too, then a zero.
        let hello = Report::Hello {
            protocol: 1,
            seed: 1 << 60,
            name: "a".repeat(3),
            software: "0.1.0".into(),
            gang: String::new(),
        };
        assert_eq!(postcard::to_stdvec(&hello).unwrap().len(), 22);
        write_frame(&mut sailor.writer().unwrap(), &hello).unwrap();
        let captain = Link::from_sailor(socket, &side).unwrap();
        assert!(!captain.is_tls());
        let mut heard = captain.reader().unwrap();
        assert_eq!(read_frame::<Report>(&mut heard).unwrap(), Some(hello));
        write_frame(&mut captain.writer().unwrap(), &Report::Ping { sent: 3 }).unwrap();
        let answer = read_frame::<Report>(&mut sailor.reader().unwrap()).unwrap();
        assert_eq!(answer, Some(Report::Ping { sent: 3 }));
    }

    #[test]
    fn a_shutdown_ends_a_read_waiting_on_the_same_link() {
        let (side, pin) = captain();
        let (sailor, captain) = linked(Some(pin), &side);
        let (sailor, captain) = (sailor.unwrap(), captain.unwrap());
        let mut read = captain.reader().unwrap();
        let waiting = thread::spawn(move || read_frame::<Report>(&mut read));
        thread::sleep(Duration::from_millis(50));
        captain.shutdown();
        assert!(matches!(waiting.join().unwrap(), Ok(None) | Err(_)));
        drop(sailor);
    }

    #[test]
    fn a_captain_that_closes_at_once_is_told_as_closed() {
        // As the captain turns away a sailor when too many log in at once
        // from one address: it shuts the connection without a word.
        for _ in 0..20 {
            let (_, pin) = captain();
            let (sailor, socket) = sockets();
            socket.shutdown(Shutdown::Both).unwrap();
            drop(socket);
            let closed = Link::to_captain(sailor, pin).unwrap_err();
            assert!(matches!(closed, LinkError::Closed), "{closed:?}");
        }
    }

    #[test]
    fn a_silent_or_garbled_start_fails_the_handshake() {
        let (side, _) = captain();
        let (sailor, socket) = sockets();
        socket
            .set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        // Nothing comes: the timeout ends the wait.
        assert!(Link::from_sailor(socket.try_clone().unwrap(), &side).is_err());
        // A TLS record header and then garbage.
        (&sailor)
            .write_all(&[0x16, 0x03, 0x01, 0x00, 0x05, 1, 2, 3, 4, 5])
            .unwrap();
        assert!(matches!(
            Link::from_sailor(socket, &side),
            Err(LinkError::Tls(_) | LinkError::Io(_))
        ));
    }
}
