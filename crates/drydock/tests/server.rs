//! The Pixelflut server over real TCP connections.

// This whole file is test code, but `allow-unwrap-in-tests` only covers
// `#[test]` functions, not the helpers shared between them.
#![allow(clippy::unwrap_used)]

use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use drydock::canvas::{Canvas, Color};
use drydock::server;
use drydock::stats::Stats;

fn start(width: u32, height: u32) -> (SocketAddr, Arc<Canvas>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let canvas = Arc::new(Canvas::new(width, height).unwrap());
    let shared = Arc::clone(&canvas);
    thread::spawn(move || server::serve(listener, shared, Stats::new(0)));
    (addr, canvas)
}

struct Client {
    writer: TcpStream,
    reader: BufReader<TcpStream>,
}

impl Client {
    fn connect(addr: SocketAddr) -> Client {
        let stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        Client {
            writer: stream.try_clone().unwrap(),
            reader: BufReader::new(stream),
        }
    }

    fn send(&mut self, data: &[u8]) {
        self.writer.write_all(data).unwrap();
    }

    fn line(&mut self) -> String {
        let mut line = String::new();
        self.reader.read_line(&mut line).unwrap();
        line
    }
}

#[test]
fn answers_size_and_reads_back_a_pixel() {
    let (addr, canvas) = start(320, 200);
    let mut client = Client::connect(addr);
    client.send(b"SIZE\nPX 10 20 c0ffee\nPX 10 20\n");
    assert_eq!(client.line(), "SIZE 320 200\n");
    assert_eq!(client.line(), "PX 10 20 c0ffee\n");
    assert_eq!(canvas.get(10, 20), Some(Color::from_u32(0xc0ffee)));
}

#[test]
fn garbage_does_not_close_the_connection() {
    let (addr, _) = start(16, 16);
    let mut client = Client::connect(addr);
    client.send(b"\x00\xff garbage\r\nPX 99999999999 0 ffffff\n");
    client.send(&[b'x'; 100_000]);
    client.send(b"\nSIZE\n");
    assert_eq!(client.line(), "SIZE 16 16\n");
}

#[test]
fn many_connections_draw_at_once() {
    const CLIENTS: u32 = 16;
    const SIDE: u32 = 64;
    let (addr, canvas) = start(SIDE, SIDE);
    let handles: Vec<_> = (0..CLIENTS)
        .map(|c| {
            thread::spawn(move || {
                let mut client = Client::connect(addr);
                let mut batch = Vec::new();
                // Each client owns every CLIENTS-th column.
                for x in (c..SIDE).step_by(CLIENTS as usize) {
                    for y in 0..SIDE {
                        writeln!(batch, "PX {x} {y} {:06x}", c + 1).unwrap();
                    }
                }
                client.send(&batch);
                // SIZE is answered only after everything before it is applied.
                client.send(b"SIZE\n");
                assert_eq!(client.line(), format!("SIZE {SIDE} {SIDE}\n"));
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    for x in 0..SIDE {
        let want = Color::from_u32(x % CLIENTS + 1);
        for y in 0..SIDE {
            assert_eq!(canvas.get(x, y), Some(want), "({x}, {y})");
        }
    }
}

#[test]
fn a_closed_connection_leaves_the_server_running() {
    let (addr, _) = start(8, 8);
    {
        let mut first = Client::connect(addr);
        // SIZE is answered only after the pixel before it is applied; without
        // waiting, the second client could read before the first is served.
        first.send(b"PX 1 1 ffffff\nSIZE\n");
        assert_eq!(first.line(), "SIZE 8 8\n");
        // An unfinished line when the connection closes.
        first.send(b"PX 1");
    }
    let mut second = Client::connect(addr);
    second.send(b"PX 1 1\n");
    assert_eq!(second.line(), "PX 1 1 ffffff\n");
}
