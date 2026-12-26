//! The bytes under a database's protocol, and the direct way to them.

use std::io::{self, ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::os::fd::{AsRawFd, RawFd};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A connection to a database, plain, inside TLS or through `ssh`.
///
/// No read and no write waits for ever: each fails with [`ErrorKind::TimedOut`] when nothing
/// moved within the [`Patience`] of the connection, and may be tried again. Who makes the
/// connection sets the first limit ([`direct`]: the limit it connects with;
/// [`super::through::open`]: long enough for `ssh` to log in), and whoever runs a statement on it
/// sets the statement's limit plus a few seconds, so that the database's own timeout is heard.
/// The protocols and TLS set none. A stream from elsewhere has to bring its own.
pub trait Stream: Read + Write + Send {}

impl<T: Read + Write + Send + ?Sized> Stream for T {}

/// How long one read or write may wait. A handle: it stays with the caller when the stream goes
/// into TLS or into a client.
#[derive(Debug, Clone)]
pub struct Patience(Arc<AtomicU64>);

impl Patience {
    pub fn new(limit: Duration) -> Self {
        let patience = Self(Arc::default());
        patience.set(limit);
        patience
    }

    pub fn set(&self, limit: Duration) {
        let millis = u64::try_from(limit.as_millis()).unwrap_or(u64::MAX);
        self.0.store(millis, Ordering::Relaxed);
    }

    fn get(&self) -> Duration {
        Duration::from_millis(self.0.load(Ordering::Relaxed))
    }
}

/// Waits until `fd` can be read or written, or has ended.
fn ready(fd: RawFd, events: libc::c_short, deadline: Instant) -> io::Result<()> {
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        // Rounded up: a wait of under a millisecond is not no wait.
        let millis = left.as_micros().div_ceil(1000);
        let mut poll = libc::pollfd {
            fd,
            events,
            revents: 0,
        };
        // SAFETY: one `pollfd`, on the stack.
        match unsafe { libc::poll(&mut poll, 1, millis.try_into().unwrap_or(i32::MAX)) } {
            0 if left.is_zero() => return Err(ErrorKind::TimedOut.into()),
            0 => {}
            -1 => {
                let error = io::Error::last_os_error();
                if error.kind() != ErrorKind::Interrupted {
                    return Err(error);
                }
            }
            _ => return Ok(()),
        }
    }
}

fn nonblocking(fd: RawFd) -> io::Result<()> {
    // SAFETY: flags of a descriptor that the caller owns.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    // SAFETY: as above.
    if flags == -1 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Two ends that do not block, waited for with `poll`: a socket, or the pipes of `ssh`.
struct Polled<R, W> {
    from: R,
    into: W,
    patience: Patience,
}

/// The stream over `from` and `into`, whose descriptors are made non-blocking.
pub(super) fn polled<R, W>(from: R, into: W, patience: Patience) -> io::Result<Box<dyn Stream>>
where
    R: Read + AsRawFd + Send + 'static,
    W: Write + AsRawFd + Send + 'static,
{
    nonblocking(from.as_raw_fd())?;
    nonblocking(into.as_raw_fd())?;
    Ok(Box::new(Polled {
        from,
        into,
        patience,
    }))
}

impl<R: Read + AsRawFd, W> Read for Polled<R, W> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let deadline = Instant::now() + self.patience.get();
        loop {
            ready(self.from.as_raw_fd(), libc::POLLIN, deadline)?;
            match self.from.read(buffer) {
                Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                other => return other,
            }
        }
    }
}

impl<R, W: Write + AsRawFd> Write for Polled<R, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let deadline = Instant::now() + self.patience.get();
        loop {
            ready(self.into.as_raw_fd(), libc::POLLOUT, deadline)?;
            match self.into.write(bytes) {
                Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                other => return other,
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.into.flush()
    }
}

/// The `detail` of `unreachable`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotReached {
    Refused,
    Timeout,
    Name,
}

/// A TCP connection, made within `limit`, which is also the first limit of its reads and writes.
pub fn direct(
    address: &str,
    port: u16,
    limit: Duration,
) -> Result<(Box<dyn Stream>, Patience), NotReached> {
    let deadline = Instant::now() + limit;
    let addresses = (address, port)
        .to_socket_addrs()
        .map_err(|_| NotReached::Name)?;
    let mut why = NotReached::Name;
    for to in addresses {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(NotReached::Timeout);
        }
        let made = TcpStream::connect_timeout(&to, left).and_then(|socket| {
            let _ = socket.set_nodelay(true);
            let patience = Patience::new(limit);
            let into = socket.try_clone()?;
            Ok((polled(socket, into, patience.clone())?, patience))
        });
        match made {
            Ok(made) => return Ok(made),
            Err(e) if e.kind() == ErrorKind::TimedOut => why = NotReached::Timeout,
            // Nothing else has a word of its own.
            Err(_) => why = NotReached::Refused,
        }
    }
    Err(why)
}
