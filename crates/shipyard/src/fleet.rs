//! The child processes: each started with its output read line by line,
//! told as events, and its end told when its output ends; all stopped
//! together.

use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Sender;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// What happens to the fleet, and on Ctrl+C.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Child `name` said `line`, on its standard output or error.
    Said { name: String, line: String },
    /// Child `name` ended: its standard output and error closed, after all
    /// it said.
    Ended(String),
    /// Ctrl+C.
    Stop,
}

/// Binds the children shipyard starts from now on to it. On Windows a
/// job object that ends every process in it once its last handle closes,
/// which is when shipyard ends, also when it is killed or crashes. The
/// handle is kept until then on purpose: closed earlier, it would end
/// shipyard too. On Unix nothing: Ctrl+C in the terminal reaches the
/// children.
#[cfg(windows)]
pub fn bind() -> io::Result<()> {
    let job = (|| {
        let job = win32job::Job::create()?;
        let mut info = job.query_extended_limit_info()?;
        info.limit_kill_on_job_close();
        job.set_extended_limit_info(&info)?;
        job.assign_current_process()?;
        Ok::<_, win32job::JobError>(job)
    })()
    .map_err(io::Error::other)?;
    // Not closed: the system closes it as shipyard ends.
    let _ = job.into_handle();
    Ok(())
}

/// Binds the children shipyard starts from now on to it; nothing to do on
/// Unix.
#[cfg(not(windows))]
pub fn bind() -> io::Result<()> {
    Ok(())
}

/// The children, by name.
pub struct Fleet {
    children: Vec<(String, Child)>,
    events: Sender<Event>,
}

impl Fleet {
    /// A fleet that tells what happens on `events`.
    pub fn new(events: Sender<Event>) -> Fleet {
        Fleet {
            children: Vec::new(),
            events,
        }
    }

    /// Starts `program` with `args` as child `name`.
    pub fn launch(&mut self, name: &str, program: &Path, args: &[OsString]) -> io::Result<()> {
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", program.display())))?;
        let stdout = child.stdout.take().expect("piped");
        let stderr = child.stderr.take().expect("piped");
        let errors = self.read(name, stderr, None);
        self.read(name, stdout, Some(errors));
        self.children.push((name.to_string(), child));
        Ok(())
    }

    /// Tells each line of `from` as said by `name`; with `other`, the
    /// reader of the child's other output, the child's end once both
    /// ended, so that its last words come before its end.
    fn read(
        &self,
        name: &str,
        from: impl Read + Send + 'static,
        other: Option<JoinHandle<()>>,
    ) -> JoinHandle<()> {
        let (name, events) = (name.to_string(), self.events.clone());
        thread::spawn(move || {
            for line in BufReader::new(from).lines().map_while(Result::ok) {
                let said = Event::Said {
                    name: name.clone(),
                    line,
                };
                if events.send(said).is_err() {
                    return;
                }
            }
            if let Some(other) = other {
                let _ = other.join();
                let _ = events.send(Event::Ended(name));
            }
        })
    }

    /// Stops all children: waits up to `grace` for those already told to
    /// stop, as Ctrl+C tells all in the terminal, then kills the rest.
    pub fn stop(&mut self, grace: Duration) {
        let until = Instant::now() + grace;
        while Instant::now() < until && !self.all_ended() {
            thread::sleep(Duration::from_millis(50));
        }
        for (_, child) in &mut self.children {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.children.clear();
    }

    fn all_ended(&mut self) -> bool {
        self.children
            .iter_mut()
            .all(|(_, child)| matches!(child.try_wait(), Ok(Some(_))))
    }

    /// How many children were started and not stopped.
    pub fn len(&self) -> usize {
        self.children.len()
    }

    pub fn is_empty(&self) -> bool {
        self.children.is_empty()
    }
}

impl Drop for Fleet {
    fn drop(&mut self) {
        self.stop(Duration::ZERO);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn sh(script: &str) -> Vec<OsString> {
        vec!["-c".into(), script.into()]
    }

    #[test]
    fn tells_what_children_say_and_when_they_end() {
        let (send, events) = mpsc::channel();
        let mut fleet = Fleet::new(send);
        fleet
            .launch(
                "talker",
                Path::new("/bin/sh"),
                &sh("echo out; echo err >&2"),
            )
            .expect("sh starts");
        let mut seen = Vec::new();
        loop {
            let event = events
                .recv_timeout(Duration::from_secs(5))
                .expect("an event");
            let ended = event == Event::Ended("talker".into());
            seen.push(event);
            if ended {
                break;
            }
        }
        for line in ["out", "err"] {
            assert!(
                seen.contains(&Event::Said {
                    name: "talker".into(),
                    line: line.into()
                }),
                "{seen:?}"
            );
        }
    }

    #[test]
    fn stopping_kills_those_still_running() {
        let (send, _events) = mpsc::channel();
        let mut fleet = Fleet::new(send);
        fleet
            .launch("sleeper", Path::new("/bin/sh"), &sh("sleep 30"))
            .expect("sh starts");
        fleet
            .launch("quick", Path::new("/bin/sh"), &sh("true"))
            .expect("sh starts");
        assert_eq!(fleet.len(), 2);
        let began = Instant::now();
        fleet.stop(Duration::from_millis(200));
        assert!(began.elapsed() < Duration::from_secs(5));
        assert!(fleet.is_empty());
    }

    #[test]
    fn a_program_that_is_not_there_says_which() {
        let (send, _events) = mpsc::channel();
        let mut fleet = Fleet::new(send);
        let error = fleet
            .launch("gone", Path::new("/nowhere/drydock"), &[])
            .expect_err("not there");
        assert!(error.to_string().contains("/nowhere/drydock"), "{error}");
    }
}
