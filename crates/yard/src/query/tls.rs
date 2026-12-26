//! TLS to a database, and the four ways of its certificate. Nothing of ours is sent before the
//! certificate is accepted.
//!
//! No TLS provider is a dependency yet: it comes with this module's build.

use super::transport::Stream;
use crate::commands::Failure;

/// Why this `yard` cannot speak TLS here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoTls {
    /// The processor lacks what the provider needs.
    Cpu,
    /// A build without TLS.
    Build,
}

/// How the certificate is checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trust {
    /// The usual roots.
    Public,
    /// The DER of the certificates of the owner's CA file.
    Authority(Vec<Vec<u8>>),
    /// Any certificate whose key the server holds; `show` decides.
    Pinned,
}

/// What comes before the handshake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    /// `SSLRequest`.
    Postgres,
    Direct,
}

/// What Core says of the certificate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    Accepted,
    New,
    Changed,
}

#[derive(Debug)]
pub enum TlsFailed {
    /// The server offers no TLS.
    NotOffered,
    UnknownAuthority,
    WrongName,
    Expired,
    NotAccepted(Shown),
    /// `show` itself failed.
    NotShown(Failure),
    Handshake,
    NoTls(NoTls),
}

pub fn usable() -> Result<(), NoTls> {
    Err(NoTls::Build)
}

/// The handshake with `name`, then `show` with the server's certificate; only `Accepted` returns
/// a stream.
pub fn connect(
    _stream: Box<dyn Stream>,
    _name: &str,
    _trust: Trust,
    _start: Start,
    _show: &mut dyn FnMut(&[u8]) -> Result<Shown, Failure>,
) -> Result<Box<dyn Stream>, TlsFailed> {
    Err(TlsFailed::NoTls(NoTls::Build))
}
