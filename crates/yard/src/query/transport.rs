//! The bytes under a database's protocol, and the direct way to them.

use std::io::{Read, Write};
use std::time::Duration;

/// A connection to a database, plain, inside TLS or through `ssh`.
pub trait Stream: Read + Write + Send {}

impl<T: Read + Write + Send + ?Sized> Stream for T {}

/// The `detail` of `unreachable`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotReached {
    Refused,
    Timeout,
    Name,
}

/// A TCP connection, made within `limit`.
pub fn direct(_address: &str, _port: u16, _limit: Duration) -> Result<Box<dyn Stream>, NotReached> {
    // Not built.
    Err(NotReached::Refused)
}
