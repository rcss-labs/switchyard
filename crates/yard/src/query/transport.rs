//! The bytes under a database's protocol, and the direct way to them.

use std::io::{self, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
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
    /// No connection for another reason, such as no route. `unreachable` without a `detail`.
    NoRoute,
}

/// A TCP connection, made within `limit`, which is also the first limit of its reads and writes.
pub fn direct(
    address: &str,
    port: u16,
    limit: Duration,
) -> Result<(Box<dyn Stream>, Patience), NotReached> {
    let addresses: Vec<_> = (address, port)
        .to_socket_addrs()
        .map_err(|_| NotReached::Name)?
        .collect();
    reach(&addresses, limit, |to, left| {
        let socket = TcpStream::connect_timeout(to, left)?;
        let _ = socket.set_nodelay(true);
        let patience = Patience::new(limit);
        let into = socket.try_clone()?;
        Ok((polled(socket, into, patience.clone())?, patience))
    })
}

/// The first of `addresses` that `connect` reaches, all of them within `limit`.
fn reach<T>(
    addresses: &[SocketAddr],
    limit: Duration,
    mut connect: impl FnMut(&SocketAddr, Duration) -> io::Result<T>,
) -> Result<T, NotReached> {
    let deadline = Instant::now() + limit;
    let mut why = NotReached::Name;
    for (at, to) in addresses.iter().enumerate() {
        let left = deadline.saturating_duration_since(Instant::now());
        // An address that does not answer leaves the ones after it their share.
        let share = left / u32::try_from(addresses.len() - at).unwrap_or(u32::MAX);
        if share.is_zero() {
            return Err(NotReached::Timeout);
        }
        why = match connect(to, share) {
            Ok(made) => return Ok(made),
            Err(e) if e.kind() == ErrorKind::TimedOut => NotReached::Timeout,
            Err(e) if e.kind() == ErrorKind::ConnectionRefused => NotReached::Refused,
            Err(_) => NotReached::NoRoute,
        };
    }
    Err(why)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addresses(count: u8) -> Vec<SocketAddr> {
        (1..=count)
            .map(|n| SocketAddr::from(([192, 0, 2, n], 5432)))
            .collect()
    }

    #[test]
    fn a_silent_address_leaves_time_for_the_next() {
        let mut given = Vec::new();
        let limit = Duration::from_secs(9);
        let made = reach(&addresses(3), limit, |to, left| {
            given.push(left);
            match given.len() {
                1 | 2 => Err(ErrorKind::TimedOut.into()),
                _ => Ok(*to),
            }
        });
        assert_eq!(made, Ok(addresses(3)[2]));
        // A third of 9 s, half of what is left, all of it: the stand-in takes no time.
        for (got, most) in given.iter().zip([3.0, 4.5, 9.0]) {
            let got = got.as_secs_f64();
            assert!(got <= most && got > most - 0.5, "{given:?}");
        }
    }

    #[test]
    fn refused_is_said_only_of_a_refusal() {
        for (kind, why) in [
            (ErrorKind::ConnectionRefused, NotReached::Refused),
            (ErrorKind::TimedOut, NotReached::Timeout),
            (ErrorKind::NetworkUnreachable, NotReached::NoRoute),
            (ErrorKind::HostUnreachable, NotReached::NoRoute),
        ] {
            let made = reach(&addresses(1), Duration::from_secs(1), |_, _| {
                Err::<(), _>(kind.into())
            });
            assert_eq!(made, Err(why), "{kind:?}");
        }
    }
}
