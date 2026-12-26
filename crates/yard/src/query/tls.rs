//! TLS to a database, and the four ways of its certificate. Nothing of ours is sent before the
//! certificate is accepted.
//!
//! The provider is `rustls_graviola::default_provider()`, always given to the builder
//! (`builder_with_provider`), never installed or taken as the process's default. It panics on a
//! processor without what it needs, so [`usable`] is asked before it is touched.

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
    /// The server's certificate is itself marked as an authority, so no CA file passes it: the
    /// sentence tells the owner to use "This certificate only".
    CaUsedAsEndEntity,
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
