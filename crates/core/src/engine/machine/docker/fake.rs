//! A Docker on a unix socket in a temp folder, for tests: canned answers by path prefix.

use std::io::{Read, Write};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Default)]
pub struct Answer {
    pub status: u16,
    pub body: Vec<u8>,
    /// Sent as chunks of this many bytes with a pause between them.
    pub chunk: Option<usize>,
    pub delay: Duration,
    /// Sent as it is, with no HTTP around it.
    pub raw: bool,
}

impl Answer {
    pub fn json(body: &str) -> Self {
        Self {
            status: 200,
            body: body.as_bytes().to_vec(),
            ..Self::default()
        }
    }
    pub fn status(status: u16) -> Self {
        Self {
            status,
            body: br#"{"message":"no"}"#.to_vec(),
            ..Self::default()
        }
    }
    pub fn chunked(mut self, size: usize) -> Self {
        self.chunk = Some(size);
        self
    }
    pub fn after(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }
}

pub struct FakeDocker {
    pub socket: PathBuf,
    routes: Arc<Mutex<Vec<(String, Answer)>>>,
    pub requests: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    _dir: tempfile::TempDir,
}

impl FakeDocker {
    pub fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("d.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        listener.set_nonblocking(true).unwrap();
        let routes: Arc<Mutex<Vec<(String, Answer)>>> = Arc::default();
        let requests: Arc<Mutex<Vec<String>>> = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        let (r, q, s) = (routes.clone(), requests.clone(), stop.clone());
        std::thread::spawn(move || {
            while !s.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut conn, _)) => {
                        let (r, q) = (r.clone(), q.clone());
                        std::thread::spawn(move || {
                            conn.set_nonblocking(false).unwrap();
                            let mut head = Vec::new();
                            let mut b = [0u8; 1];
                            while !head.ends_with(b"\r\n\r\n") {
                                if conn.read(&mut b).unwrap_or(0) == 0 {
                                    return;
                                }
                                head.push(b[0]);
                            }
                            let line = String::from_utf8_lossy(&head)
                                .lines()
                                .next()
                                .unwrap_or("")
                                .to_string();
                            q.lock().unwrap().push(line.clone());
                            let path = line.split(' ').nth(1).unwrap_or("").to_string();
                            let answer = r
                                .lock()
                                .unwrap()
                                .iter()
                                .find(|(p, _)| path.starts_with(p.as_str()))
                                .map(|(_, a)| a.clone())
                                .unwrap_or_else(|| Answer::status(404));
                            std::thread::sleep(answer.delay);
                            let _ = send(&mut conn, &answer);
                        });
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(5)),
                }
            }
        });
        Self {
            socket,
            routes,
            requests,
            stop,
            _dir: dir,
        }
    }

    /// Answers every request whose path starts with `prefix` (the first route that fits wins,
    /// so the longer prefixes go first).
    pub fn route(&self, prefix: &str, answer: Answer) {
        let mut routes = self.routes.lock().unwrap();
        routes.retain(|(p, _)| p != prefix);
        routes.push((prefix.to_string(), answer));
        routes.sort_by_key(|(p, _)| std::cmp::Reverse(p.len()));
    }

    pub fn asked(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for FakeDocker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn send(conn: &mut std::os::unix::net::UnixStream, a: &Answer) -> std::io::Result<()> {
    if a.raw {
        return conn.write_all(&a.body);
    }
    let reason = if a.status == 200 { "OK" } else { "Error" };
    match a.chunk {
        None => {
            write!(
                conn,
                "HTTP/1.1 {} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
                a.status,
                a.body.len()
            )?;
            conn.write_all(&a.body)
        }
        Some(size) => {
            write!(
                conn,
                "HTTP/1.1 {} {reason}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n",
                a.status
            )?;
            for part in a.body.chunks(size) {
                write!(conn, "{:x}\r\n", part.len())?;
                conn.write_all(part)?;
                conn.write_all(b"\r\n")?;
                conn.flush()?;
                std::thread::sleep(Duration::from_millis(2));
            }
            conn.write_all(b"0\r\n\r\n")
        }
    }
}
