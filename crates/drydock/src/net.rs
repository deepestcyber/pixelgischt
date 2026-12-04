//! Accepting TCP connections, shared by the Pixelflut server and the control
//! connection.

use std::io::{self, ErrorKind};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

/// Pause after a failed `accept`, e.g. when out of file descriptors, so the
/// accept loop does not spin.
const ACCEPT_BACKOFF: Duration = Duration::from_millis(50);

/// Accepts connections forever and runs `serve` for each on its own thread.
///
/// An error of a single connection ends only that connection; it is logged
/// with `name` unless the client simply went away.
pub fn accept_loop<F>(listener: TcpListener, name: &'static str, serve: F)
where
    F: Fn(TcpStream) -> io::Result<()> + Send + Sync + 'static,
{
    let serve = Arc::new(serve);
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => spawn(stream, name, Arc::clone(&serve)),
            Err(e) => {
                eprintln!("drydock: {name}: accepting a connection failed: {e}");
                thread::sleep(ACCEPT_BACKOFF);
            }
        }
    }
}

fn spawn<F>(stream: TcpStream, name: &'static str, serve: Arc<F>)
where
    F: Fn(TcpStream) -> io::Result<()> + Send + Sync + 'static,
{
    let spawned = thread::Builder::new()
        .name(format!("{name}-connection"))
        .spawn(move || {
            let peer = stream
                .peer_addr()
                .map_or_else(|_| "unknown peer".to_string(), |a| a.to_string());
            if let Err(e) = serve(stream)
                && !is_disconnect(&e)
            {
                eprintln!("drydock: {name}: connection {peer}: {e}");
            }
        });
    if let Err(e) = spawned {
        eprintln!("drydock: {name}: starting a connection thread failed: {e}");
    }
}

/// A client going away mid-stream is normal, not worth a log line.
fn is_disconnect(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::BrokenPipe
    )
}
