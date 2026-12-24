//! A client for the Docker Engine API on a local unix socket.
//!
//! It reads, with one exception: [`DockerSocket::stop_container`], for the owner's "Stop" on one
//! container. The path of a request comes from [`Endpoint`] or a checked container id, never
//! from any other string.

use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// What Core asks Docker. Container ids are checked to be hex before they go into a path.
#[derive(Debug, Clone, Copy)]
pub enum Endpoint<'a> {
    Version,
    Info,
    Containers,
    Inspect(&'a str),
    Stats(&'a str),
    DiskUsage,
}

fn id_ok(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Endpoint<'_> {
    fn path(&self) -> Option<String> {
        match *self {
            Endpoint::Version => Some("/version".into()),
            Endpoint::Info => Some("/info".into()),
            Endpoint::Containers => Some("/containers/json".into()),
            Endpoint::Inspect(id) if id_ok(id) => Some(format!("/containers/{id}/json")),
            Endpoint::Stats(id) if id_ok(id) => {
                Some(format!("/containers/{id}/stats?stream=false&one-shot=true"))
            }
            Endpoint::DiskUsage => Some("/system/df".into()),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// For the whole request, connecting and reading the answer.
    pub time: Duration,
    pub body_bytes: usize,
}

impl Limits {
    pub const QUICK: Limits = Limits {
        time: Duration::from_secs(2),
        body_bytes: 8 << 20,
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GetError {
    /// The socket file is not there (a stale link left by an engine that is gone).
    Missing,
    Refused,
    Denied,
    /// No answer, or no whole answer, in time.
    TooSlow,
    TooBig,
    /// Docker answered with this status; 404 means the container is gone.
    Status(u16),
    Garbage,
    Io,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerSocket {
    path: PathBuf,
}

impl DockerSocket {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn get(&self, what: Endpoint<'_>, limits: Limits) -> Result<Vec<u8>, GetError> {
        let path = what.path().ok_or(GetError::Garbage)?;
        self.send("GET", &path, limits)
    }

    /// Docker's own stop: a signal, and after its grace period a kill.
    pub fn stop_container(&self, id: &str, limits: Limits) -> Result<(), GetError> {
        if !id_ok(id) {
            return Err(GetError::Garbage);
        }
        self.send("POST", &format!("/containers/{id}/stop"), limits)
            .map(|_| ())
    }

    fn send(&self, method: &str, path: &str, limits: Limits) -> Result<Vec<u8>, GetError> {
        let deadline = Instant::now() + limits.time;
        let mut stream = connect(&self.path).map_err(connect_error)?;
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: docker\r\nUser-Agent: switchyard-core\r\n\
             Content-Length: 0\r\nAccept: application/json\r\nConnection: close\r\n\r\n"
        );
        // macOS refuses a timeout on a socket whose peer has gone: then nothing blocks anyway
        let _ = stream.set_write_timeout(Some(left(deadline)?));
        stream.write_all(request.as_bytes()).map_err(read_error)?;
        let mut raw = Vec::new();
        let mut buf = [0u8; 16 * 1024];
        loop {
            match decode(&raw, limits.body_bytes, false) {
                Decoded::Done { status, body } => return finish(status, body),
                Decoded::Bad => return Err(GetError::Garbage),
                Decoded::TooBig => return Err(GetError::TooBig),
                Decoded::Need => {}
            }
            let _ = stream.set_read_timeout(Some(left(deadline)?));
            match stream.read(&mut buf) {
                Ok(0) => {
                    return match decode(&raw, limits.body_bytes, true) {
                        Decoded::Done { status, body } => finish(status, body),
                        Decoded::TooBig => Err(GetError::TooBig),
                        _ => Err(GetError::Garbage),
                    }
                }
                Ok(n) => raw.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(read_error(e)),
            }
        }
    }
}

fn finish(status: u16, body: Vec<u8>) -> Result<Vec<u8>, GetError> {
    if (200..300).contains(&status) {
        Ok(body)
    } else {
        Err(GetError::Status(status))
    }
}

fn left(deadline: Instant) -> Result<Duration, GetError> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        Err(GetError::TooSlow)
    } else {
        Ok(left)
    }
}

fn read_error(e: std::io::Error) -> GetError {
    use std::io::ErrorKind::*;
    match e.kind() {
        WouldBlock | TimedOut => GetError::TooSlow,
        PermissionDenied => GetError::Denied,
        _ => GetError::Io,
    }
}

fn connect_error(e: std::io::Error) -> GetError {
    use std::io::ErrorKind::*;
    match e.kind() {
        NotFound => GetError::Missing,
        ConnectionRefused => GetError::Refused,
        PermissionDenied => GetError::Denied,
        // a full queue of a daemon that does not accept
        WouldBlock | TimedOut => GetError::TooSlow,
        _ => GetError::Io,
    }
}

/// `UnixStream::connect` waits for ever when the daemon does not accept and its queue is full.
fn connect(path: &Path) -> std::io::Result<UnixStream> {
    use std::os::fd::FromRawFd;
    let bytes = path.as_os_str().as_bytes();
    // SAFETY: an all-zero sockaddr_un is valid; the path is copied below its size.
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    if bytes.len() >= addr.sun_path.len() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    addr.sun_family = libc::AF_UNIX as _;
    for (to, from) in addr.sun_path.iter_mut().zip(bytes) {
        *to = *from as _;
    }
    #[cfg(target_os = "macos")]
    {
        addr.sun_len = std::mem::size_of::<libc::sockaddr_un>() as u8;
    }
    // SAFETY: plain system calls on a descriptor owned here; it is closed on every error path
    // and otherwise handed to the UnixStream.
    unsafe {
        let fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0);
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let flags = libc::fcntl(fd, libc::F_GETFL);
        libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
        libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        let rc = libc::connect(
            fd,
            &addr as *const libc::sockaddr_un as *const libc::sockaddr,
            std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t,
        );
        if rc != 0 {
            let e = std::io::Error::last_os_error();
            libc::close(fd);
            // not accepted at once: an answer that does not come
            return Err(match e.raw_os_error() {
                Some(libc::EAGAIN) | Some(libc::EINPROGRESS) => std::io::ErrorKind::TimedOut.into(),
                _ => e,
            });
        }
        libc::fcntl(fd, libc::F_SETFL, flags);
        Ok(UnixStream::from_raw_fd(fd))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Decoded {
    /// More bytes are needed.
    Need,
    Done {
        status: u16,
        body: Vec<u8>,
    },
    Bad,
    TooBig,
}

const HEADER_LIMIT: usize = 16 * 1024;

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// The answer in `raw` so far. `eof` says that nothing more will come, which ends a body that
/// has neither a length nor chunks.
pub fn decode(raw: &[u8], max_body: usize, eof: bool) -> Decoded {
    let Some(end) = find(raw, b"\r\n\r\n") else {
        return if raw.len() > HEADER_LIMIT {
            Decoded::Bad
        } else {
            Decoded::Need
        };
    };
    if end > HEADER_LIMIT {
        return Decoded::Bad;
    }
    let Ok(head) = std::str::from_utf8(&raw[..end]) else {
        return Decoded::Bad;
    };
    let mut lines = head.split("\r\n");
    let status: Option<u16> = lines
        .next()
        .filter(|l| l.starts_with("HTTP/1."))
        .and_then(|l| l.split(' ').nth(1))
        .and_then(|s| s.parse().ok());
    let Some(status) = status else {
        return Decoded::Bad;
    };
    let (mut length, mut chunked) = (None, false);
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            return Decoded::Bad;
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("content-length") {
            match value.parse::<usize>() {
                Ok(n) => length = Some(n),
                Err(_) => return Decoded::Bad,
            }
        } else if name.eq_ignore_ascii_case("transfer-encoding")
            && value.to_ascii_lowercase().contains("chunked")
        {
            chunked = true;
        }
    }
    let body = &raw[end + 4..];
    if status == 204 || status == 304 || (100..200).contains(&status) {
        return Decoded::Done {
            status,
            body: Vec::new(),
        };
    }
    if chunked {
        return decode_chunks(status, body, max_body);
    }
    match length {
        Some(n) if n > max_body => Decoded::TooBig,
        Some(n) if body.len() >= n => Decoded::Done {
            status,
            body: body[..n].to_vec(),
        },
        Some(_) if eof => Decoded::Bad,
        None if body.len() > max_body => Decoded::TooBig,
        None if eof => Decoded::Done {
            status,
            body: body.to_vec(),
        },
        _ => Decoded::Need,
    }
}

fn decode_chunks(status: u16, mut rest: &[u8], max_body: usize) -> Decoded {
    let mut body = Vec::new();
    loop {
        let Some(eol) = find(rest, b"\r\n") else {
            return if rest.len() > 64 {
                Decoded::Bad
            } else {
                Decoded::Need
            };
        };
        let Ok(line) = std::str::from_utf8(&rest[..eol]) else {
            return Decoded::Bad;
        };
        let size = line.split(';').next().unwrap_or("").trim();
        let Ok(size) = usize::from_str_radix(size, 16) else {
            return Decoded::Bad;
        };
        rest = &rest[eol + 2..];
        if size == 0 {
            // trailers end with an empty line
            loop {
                let Some(eol) = find(rest, b"\r\n") else {
                    return Decoded::Need;
                };
                if eol == 0 {
                    return Decoded::Done { status, body };
                }
                rest = &rest[eol + 2..];
            }
        }
        if body.len().saturating_add(size) > max_body {
            return Decoded::TooBig;
        }
        if rest.len() < size + 2 {
            return Decoded::Need;
        }
        if &rest[size..size + 2] != b"\r\n" {
            return Decoded::Bad;
        }
        body.extend_from_slice(&rest[..size]);
        rest = &rest[size + 2..];
    }
}

#[cfg(test)]
mod tests {
    use super::super::fake::{Answer, FakeDocker};
    use super::*;

    fn get(d: &FakeDocker, what: Endpoint<'_>) -> Result<Vec<u8>, GetError> {
        DockerSocket::new(d.socket.clone()).get(what, Limits::QUICK)
    }

    #[test]
    fn a_chunked_answer_is_put_together() {
        let d = FakeDocker::start();
        let body = format!(r#"{{"Version":"{}"}}"#, "7".repeat(5000));
        d.route("/version", Answer::json(&body).chunked(700));
        assert_eq!(get(&d, Endpoint::Version).unwrap(), body.as_bytes());
    }

    #[test]
    fn it_sends_one_get_with_a_path_from_the_endpoints_only() {
        let d = FakeDocker::start();
        d.route("/containers/", Answer::json("{}"));
        let id = "a81d55e0c9f2";
        get(&d, Endpoint::Stats(id)).unwrap();
        get(&d, Endpoint::Inspect(id)).unwrap();
        // an id that is not hex never reaches the socket
        assert_eq!(
            get(&d, Endpoint::Inspect("x/../../v1.0/containers/create")),
            Err(GetError::Garbage)
        );
        assert_eq!(
            d.asked(),
            [
                "GET /containers/a81d55e0c9f2/stats?stream=false&one-shot=true HTTP/1.1",
                "GET /containers/a81d55e0c9f2/json HTTP/1.1"
            ]
        );
    }

    #[test]
    fn a_missing_container_is_a_status_not_an_empty_answer() {
        let d = FakeDocker::start();
        d.route("/containers/", Answer::status(404));
        assert_eq!(get(&d, Endpoint::Stats("ab12")), Err(GetError::Status(404)));
    }

    #[test]
    fn an_answer_that_does_not_come_in_time_is_too_slow() {
        let d = FakeDocker::start();
        d.route("/info", Answer::json("{}").after(Duration::from_secs(3)));
        let began = Instant::now();
        let limits = Limits {
            time: Duration::from_millis(300),
            body_bytes: 1000,
        };
        let r = DockerSocket::new(d.socket.clone()).get(Endpoint::Info, limits);
        assert_eq!(r, Err(GetError::TooSlow));
        assert!(began.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn a_trickling_answer_is_cut_off_at_the_time_limit_as_a_whole() {
        let d = FakeDocker::start();
        // 40 chunks, 2 ms apart is quick; make the whole too long for the limit instead
        d.route("/info", Answer::json(&"x".repeat(4000)).chunked(1));
        let limits = Limits {
            time: Duration::from_millis(500),
            body_bytes: 1 << 20,
        };
        let began = Instant::now();
        let r = DockerSocket::new(d.socket.clone()).get(Endpoint::Info, limits);
        assert_eq!(r, Err(GetError::TooSlow));
        assert!(began.elapsed() < Duration::from_millis(1500));
    }

    #[test]
    fn garbage_and_oversize_answers_are_refused() {
        let d = FakeDocker::start();
        d.route(
            "/version",
            Answer {
                raw: true,
                body: b"\x00\x01 not http at all\r\n\r\n".to_vec(),
                ..Answer::default()
            },
        );
        assert_eq!(get(&d, Endpoint::Version), Err(GetError::Garbage));
        d.route("/info", Answer::json(&"y".repeat(5000)));
        let small = Limits {
            time: Duration::from_secs(2),
            body_bytes: 1000,
        };
        let sock = DockerSocket::new(d.socket.clone());
        assert_eq!(sock.get(Endpoint::Info, small), Err(GetError::TooBig));
        d.route("/system/df", Answer::json(&"y".repeat(5000)).chunked(100));
        assert_eq!(sock.get(Endpoint::DiskUsage, small), Err(GetError::TooBig));
    }

    #[test]
    fn a_socket_nobody_listens_on_is_refused_and_a_closed_one_is_denied() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.sock");
        drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
        let sock = DockerSocket::new(path.clone());
        assert_eq!(
            sock.get(Endpoint::Info, Limits::QUICK),
            Err(GetError::Refused)
        );
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o0)).unwrap();
        let _live = std::os::unix::net::UnixListener::bind(dir.path().join("live.sock")).unwrap();
        let live = dir.path().join("live.sock");
        std::fs::set_permissions(&live, std::fs::Permissions::from_mode(0o0)).unwrap();
        // root may open anything
        if unsafe { libc::geteuid() } != 0 {
            assert_eq!(
                DockerSocket::new(live).get(Endpoint::Info, Limits::QUICK),
                Err(GetError::Denied)
            );
        }
        assert_eq!(
            DockerSocket::new(dir.path().join("gone.sock")).get(Endpoint::Info, Limits::QUICK),
            Err(GetError::Missing)
        );
    }

    #[test]
    fn decoding_waits_for_a_whole_answer() {
        let whole = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello";
        for n in 0..whole.len() {
            assert_eq!(decode(&whole[..n], 100, false), Decoded::Need, "{n}");
        }
        assert!(matches!(
            decode(whole, 100, false),
            Decoded::Done { status: 200, .. }
        ));
        let chunked = b"HTTP/1.1 200 OK\r\ntransfer-encoding: Chunked\r\n\r\n3;x=y\r\nabc\r\n2\r\nde\r\n0\r\nTrailer: 1\r\n\r\n";
        assert_eq!(
            decode(chunked, 100, false),
            Decoded::Done {
                status: 200,
                body: b"abcde".to_vec()
            }
        );
        assert_eq!(
            decode(&chunked[..chunked.len() - 3], 100, false),
            Decoded::Need
        );
        assert_eq!(
            decode(b"HTTP/1.1 200 OK\r\n\r\n3\r\nabcX", 100, true),
            Decoded::Done {
                status: 200,
                body: b"3\r\nabcX".to_vec()
            }
        );
        let bad = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n";
        assert_eq!(decode(bad, 100, false), Decoded::Bad);
    }
}
