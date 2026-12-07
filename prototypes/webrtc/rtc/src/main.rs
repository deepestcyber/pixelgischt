//! Throwaway prototype: answers WebRTC offers from phones with str0m and
//! talks to them over DataChannels, directly on the LAN.
//!
//! Usage: rtc-prototype LAN-IP
//!
//! Reads offers on stdin, one per line: `ID<TAB>SDP` with line breaks in the
//! SDP written as `\n`. Writes answers to stdout the same way. Logs to stderr.

use std::collections::{BTreeSet, VecDeque};
use std::io::{self, BufRead, ErrorKind, Write};
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use str0m::change::SdpOffer;
use str0m::channel::ChannelId;
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc};

fn main() {
    let ip: IpAddr = std::env::args()
        .nth(1)
        .expect("usage: rtc-prototype LAN-IP")
        .parse()
        .expect("an IP address");
    let out = Arc::new(Mutex::new(io::stdout()));
    for line in io::stdin().lock().lines() {
        let line = line.expect("stdin");
        let Some((id, sdp)) = line.split_once('\t') else {
            eprintln!("rtc: bad line");
            continue;
        };
        let (id, sdp) = (id.to_string(), sdp.replace("\\n", "\r\n"));
        let out = Arc::clone(&out);
        thread::spawn(move || {
            if let Err(e) = session(ip, &id, &sdp, &out) {
                eprintln!("rtc {id}: {e}");
            }
        });
    }
}

fn session(ip: IpAddr, id: &str, sdp: &str, out: &Mutex<io::Stdout>) -> Result<(), String> {
    let socket = UdpSocket::bind((ip, 0)).map_err(|e| e.to_string())?;
    let local = socket.local_addr().map_err(|e| e.to_string())?;
    let mut rtc = Rtc::new(Instant::now());
    let candidate = Candidate::host(local, "udp").map_err(|e| e.to_string())?;
    rtc.add_local_candidate(candidate);
    let offer = SdpOffer::from_sdp_string(sdp).map_err(|e| format!("offer: {e}"))?;
    let answer = rtc
        .sdp_api()
        .accept_offer(offer)
        .map_err(|e| format!("accept: {e}"))?;
    {
        let mut out = out.lock().expect("stdout");
        let text = answer.to_sdp_string().replace("\r\n", "\\n");
        writeln!(out, "{id}\t{text}").map_err(|e| e.to_string())?;
        out.flush().map_err(|e| e.to_string())?;
    }
    eprintln!("rtc {id}: answered, listening on {local}");

    let started = Instant::now();
    let mut sources: BTreeSet<SocketAddr> = BTreeSet::new();
    let mut input = Stick::default();
    // Pongs go back on the channel the ping came on, oldest first.
    let mut replies: VecDeque<(ChannelId, String)> = VecDeque::new();
    let mut buf = vec![0; 2000];
    loop {
        // Replies to send, one mutation each, then drain.
        if let Some((ch, reply)) = replies.pop_front()
            && let Some(mut channel) = rtc.channel(ch)
        {
            let _ = channel.write(false, reply.as_bytes());
        }
        let timeout = loop {
            match rtc.poll_output().map_err(|e| e.to_string())? {
                Output::Timeout(t) => break t,
                Output::Transmit(t) => {
                    let _ = socket.send_to(&t.contents, t.destination);
                }
                Output::Event(e) => match e {
                    Event::IceConnectionStateChange(state) => {
                        eprintln!("rtc {id}: ICE {state:?} after {:?}", started.elapsed());
                        if state == IceConnectionState::Disconnected {
                            eprintln!("rtc {id}: gone; {}", input.summary());
                            return Ok(());
                        }
                    }
                    Event::Connected => {
                        eprintln!("rtc {id}: connected after {:?}", started.elapsed());
                    }
                    Event::ChannelOpen(ch, label) => {
                        eprintln!("rtc {id}: channel {label:?} open ({ch:?})");
                    }
                    Event::ChannelData(data) => {
                        let text = String::from_utf8_lossy(&data.data);
                        if let Some(rest) = text.strip_prefix("ping ") {
                            replies.push_back((data.id, format!("pong {rest}")));
                        } else if let Some(rest) = text.strip_prefix("stick ") {
                            input.take(rest);
                        } else if let Some(rest) = text.strip_prefix("report ") {
                            eprintln!("rtc {id}: phone says: {rest}");
                        } else {
                            eprintln!("rtc {id}: data {text:?}");
                        }
                    }
                    Event::ChannelClose(_) => {
                        eprintln!("rtc {id}: channel closed; {}", input.summary());
                    }
                    _ => {}
                },
            }
        };
        if !replies.is_empty() {
            continue;
        }
        if input.due() {
            eprintln!(
                "rtc {id}: {}; {} in the last 5 s",
                input.summary(),
                input.received - input.reported
            );
            input.reported = input.received;
        }
        let wait = timeout
            .saturating_duration_since(Instant::now())
            .clamp(Duration::from_millis(1), Duration::from_millis(100));
        socket
            .set_read_timeout(Some(wait))
            .map_err(|e| e.to_string())?;
        buf.resize(2000, 0);
        let input_now = match socket.recv_from(&mut buf) {
            Ok((n, source)) => {
                buf.truncate(n);
                if sources.insert(source) {
                    eprintln!("rtc {id}: packets from {source}");
                }
                Input::Receive(
                    Instant::now(),
                    Receive {
                        proto: Protocol::Udp,
                        source,
                        destination: local,
                        contents: buf.as_slice().try_into().map_err(|e| format!("{e:?}"))?,
                    },
                )
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                Input::Timeout(Instant::now())
            }
            Err(e) => return Err(e.to_string()),
        };
        rtc.handle_input(input_now).map_err(|e| e.to_string())?;
        if started.elapsed() > Duration::from_secs(600) {
            eprintln!("rtc {id}: ten minutes, done; {}", input.summary());
            return Ok(());
        }
    }
}

/// Joystick messages on the unreliable channel: `stick X Y SEQ`.
#[derive(Default)]
struct Stick {
    received: u64,
    /// `received` at the last report.
    reported: u64,
    highest: u64,
    late: u64,
    since: Option<Instant>,
    last_report: Option<Instant>,
}

impl Stick {
    fn take(&mut self, rest: &str) {
        let seq: u64 = rest
            .split_whitespace()
            .nth(2)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        self.received += 1;
        if seq < self.highest {
            self.late += 1;
        }
        self.highest = self.highest.max(seq);
        self.since.get_or_insert_with(Instant::now);
    }

    fn due(&mut self) -> bool {
        let Some(since) = self.since else {
            return false;
        };
        let last = self.last_report.get_or_insert(since);
        if last.elapsed() >= Duration::from_secs(5) {
            *last = Instant::now();
            true
        } else {
            false
        }
    }

    fn summary(&self) -> String {
        let lost = (self.highest + 1).saturating_sub(self.received);
        let rate = self
            .since
            .map(|s| self.received as f64 / s.elapsed().as_secs_f64().max(0.001))
            .unwrap_or(0.0);
        format!(
            "stick: {} received ({rate:.0}/s), {lost} lost, {} out of order",
            self.received, self.late
        )
    }
}
