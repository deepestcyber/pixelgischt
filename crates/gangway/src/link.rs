//! One WebRTC connection, driven by str0m over a UDP socket of its own.
//!
//! str0m does no I/O itself: [`Link::poll`] hands it the packets that come
//! in and the time, sends what it wants sent, and returns what happened.

use std::io::{self, ErrorKind};
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use str0m::change::{SdpAnswer, SdpOffer, SdpPendingOffer};
use str0m::channel::{ChannelConfig, ChannelId};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc, RtcError};

/// The largest UDP datagram expected.
const DATAGRAM: usize = 2000;

#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("network: {0}")]
    Io(#[from] io::Error),
    #[error("WebRTC: {0}")]
    Rtc(#[from] RtcError),
    #[error("session description: {0}")]
    Sdp(String),
}

/// What happened on a link.
#[derive(Debug, PartialEq)]
pub enum Happening {
    /// A data channel opened.
    Open { id: ChannelId, label: String },
    /// A message came on a channel, text or binary.
    Data {
        id: ChannelId,
        binary: bool,
        data: Vec<u8>,
    },
    /// A channel closed.
    Closed(ChannelId),
    /// The other side is gone.
    Gone,
}

/// A WebRTC connection on its own UDP socket.
pub struct Link {
    rtc: Rtc,
    socket: UdpSocket,
    local: SocketAddr,
    buf: Vec<u8>,
}

impl Link {
    /// A connection on a new socket at `ip`, which the other side reaches.
    fn bind(ip: IpAddr) -> Result<Link, LinkError> {
        let socket = UdpSocket::bind((ip, 0))?;
        let local = socket.local_addr()?;
        let mut rtc = Rtc::new(Instant::now());
        let candidate = Candidate::host(local, "udp").map_err(|e| LinkError::Sdp(e.to_string()))?;
        rtc.add_local_candidate(candidate);
        Ok(Link {
            rtc,
            socket,
            local,
            buf: vec![0; DATAGRAM],
        })
    }

    /// Answers a phone's offer: the link and the answer to send back.
    pub fn answer(ip: IpAddr, offer: &str) -> Result<(Link, String), LinkError> {
        let mut link = Link::bind(ip)?;
        let offer = SdpOffer::from_sdp_string(offer).map_err(|e| LinkError::Sdp(e.to_string()))?;
        let answer = link.rtc.sdp_api().accept_offer(offer)?;
        Ok((link, answer.to_sdp_string()))
    }

    /// Makes an offer with `channels`, as a phone does: the link, the offer
    /// to send and what [`Link::accept`] needs. For tests.
    pub fn offer(
        ip: IpAddr,
        channels: Vec<ChannelConfig>,
    ) -> Result<(Link, String, SdpPendingOffer), LinkError> {
        let mut link = Link::bind(ip)?;
        let mut api = link.rtc.sdp_api();
        for channel in channels {
            api.add_channel_with_config(channel);
        }
        let (offer, pending) = api
            .apply()
            .ok_or_else(|| LinkError::Sdp("nothing to offer".into()))?;
        Ok((link, offer.to_sdp_string(), pending))
    }

    /// Takes the answer to an offer from [`Link::offer`].
    pub fn accept(&mut self, pending: SdpPendingOffer, answer: &str) -> Result<(), LinkError> {
        let answer =
            SdpAnswer::from_sdp_string(answer).map_err(|e| LinkError::Sdp(e.to_string()))?;
        self.rtc.sdp_api().accept_answer(pending, answer)?;
        Ok(())
    }

    /// The local address of the link's socket.
    pub fn local(&self) -> SocketAddr {
        self.local
    }

    /// Sends `data` as text on channel `id`; false when the channel is not
    /// open or its buffer is full. Goes out with the next [`Link::poll`].
    pub fn send(&mut self, id: ChannelId, data: &[u8]) -> Result<bool, LinkError> {
        match self.rtc.channel(id) {
            Some(mut channel) => Ok(channel.write(false, data)?),
            None => Ok(false),
        }
    }

    /// Sends `data` as a binary message on channel `id`; false when the
    /// channel is not open or its buffer is full.
    pub fn send_binary(&mut self, id: ChannelId, data: &[u8]) -> Result<bool, LinkError> {
        match self.rtc.channel(id) {
            Some(mut channel) => Ok(channel.write(true, data)?),
            None => Ok(false),
        }
    }

    /// Drives the link for at most `wait`, and returns as soon as something
    /// happened.
    pub fn poll(&mut self, wait: Duration) -> Result<Vec<Happening>, LinkError> {
        let deadline = Instant::now() + wait;
        let mut happened = Vec::new();
        loop {
            let timeout = self.drain(&mut happened)?;
            if !self.rtc.is_alive() {
                happened.push(Happening::Gone);
                return Ok(happened);
            }
            let now = Instant::now();
            if !happened.is_empty() || now >= deadline {
                return Ok(happened);
            }
            let until = timeout.min(deadline);
            let wait = until
                .saturating_duration_since(now)
                .max(Duration::from_millis(1));
            let input = receive(&self.socket, &mut self.buf, self.local, wait)?;
            self.rtc.handle_input(input)?;
        }
    }

    /// Sends what str0m wants sent and collects its events, until it names
    /// the time it wants to be called again.
    fn drain(&mut self, happened: &mut Vec<Happening>) -> Result<Instant, LinkError> {
        loop {
            match self.rtc.poll_output()? {
                Output::Timeout(t) => return Ok(t),
                Output::Transmit(t) => {
                    // A lost datagram is what UDP does; WebRTC copes.
                    let _ = self.socket.send_to(&t.contents, t.destination);
                }
                Output::Event(event) => match event {
                    Event::ChannelOpen(id, label) => happened.push(Happening::Open { id, label }),
                    Event::ChannelData(data) => happened.push(Happening::Data {
                        id: data.id,
                        binary: data.binary,
                        data: data.data,
                    }),
                    Event::ChannelClose(id) => happened.push(Happening::Closed(id)),
                    Event::IceConnectionStateChange(IceConnectionState::Disconnected) => {
                        happened.push(Happening::Gone);
                    }
                    _ => {}
                },
            }
        }
    }
}

/// Waits up to `wait` for a datagram on `socket`, at `local`, into `buf`.
fn receive<'a>(
    socket: &UdpSocket,
    buf: &'a mut Vec<u8>,
    local: SocketAddr,
    wait: Duration,
) -> Result<Input<'a>, LinkError> {
    socket.set_read_timeout(Some(wait))?;
    buf.resize(DATAGRAM, 0);
    match socket.recv_from(buf) {
        Ok((n, source)) => {
            buf.truncate(n);
            // Not STUN, DTLS or RTP: someone else's, ignored.
            let Ok(contents) = buf.as_slice().try_into() else {
                return Ok(Input::Timeout(Instant::now()));
            };
            Ok(Input::Receive(
                Instant::now(),
                Receive {
                    proto: Protocol::Udp,
                    source,
                    destination: local,
                    contents,
                },
            ))
        }
        // A refused or reset datagram from earlier is no reason to stop.
        Err(e)
            if matches!(
                e.kind(),
                ErrorKind::WouldBlock
                    | ErrorKind::TimedOut
                    | ErrorKind::ConnectionRefused
                    | ErrorKind::ConnectionReset
            ) =>
        {
            Ok(Input::Timeout(Instant::now()))
        }
        Err(e) => Err(e.into()),
    }
}
