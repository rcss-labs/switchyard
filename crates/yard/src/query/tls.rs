//! TLS to a database, and the four ways of its certificate. Nothing of ours is sent before the
//! certificate is accepted.
//!
//! The provider is `rustls_graviola::default_provider()`, always given to the builder
//! (`builder_with_provider`), never installed or taken as the process's default. It panics on a
//! processor without what it needs, so [`usable`] is asked before it is touched.

use super::transport::Stream;
use crate::commands::Failure;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{Resumption, WebPkiServerVerifier};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    CertificateError, ClientConfig, ClientConnection, DigitallySignedStruct, RootCertStore,
    SignatureScheme, StreamOwned,
};
use std::io;
use std::sync::Arc;

/// Why this `yard` cannot speak TLS here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoTls {
    /// The processor lacks what the provider needs.
    Cpu,
    /// A build without TLS.
    Build,
}

impl NoTls {
    /// What is said of `computer`.
    pub fn sentence(self, computer: &str) -> String {
        match self {
            NoTls::Cpu => {
                format!("The processor of {computer} is too old for Switchyard's TLS.")
            }
            NoTls::Build => format!("Switchyard on {computer} cannot speak TLS yet."),
        }
    }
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
    /// The server did not go on with the handshake in time.
    Timeout,
    /// The connection ended in the handshake. Through a server, ask the tunnel first.
    Closed,
    Handshake,
    NoTls(NoTls),
}

/// Whether the processor has all that the provider needs. It panics without, and its own check
/// leaves some of these out.
fn processor() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::is_x86_feature_detected as has;
        has!("aes")
            && has!("pclmulqdq")
            && has!("ssse3")
            && has!("avx")
            && has!("avx2")
            && has!("bmi1")
            && has!("bmi2")
            && has!("adx")
    }
    #[cfg(target_arch = "aarch64")]
    {
        use std::arch::is_aarch64_feature_detected as has;
        has!("neon") && has!("aes") && has!("pmull") && has!("sha2")
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        false
    }
}

#[cfg(test)]
thread_local! {
    /// A test's word on the processor.
    static OLD_PROCESSOR: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn usable() -> Result<(), NoTls> {
    #[cfg(test)]
    if OLD_PROCESSOR.get() {
        return Err(NoTls::Cpu);
    }
    if processor() {
        Ok(())
    } else {
        Err(NoTls::Cpu)
    }
}

/// Takes any certificate: `show` decides about it. The handshake's signature is still checked,
/// so the server has the certificate's key.
#[derive(Debug)]
struct Pinned(Arc<CryptoProvider>);

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// The usual check of chain and name, with two of its errors read as what they are.
#[derive(Debug)]
struct Chain {
    usual: Arc<WebPkiServerVerifier>,
    /// The certificates of the owner's file; none for the public roots.
    own: Vec<Vec<u8>>,
}

impl ServerCertVerifier for Chain {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let unknown = rustls::Error::InvalidCertificate(CertificateError::UnknownIssuer);
        self.usual
            .verify_server_cert(end_entity, intermediates, server_name, ocsp, now)
            .map_err(|error| match &error {
                // A signature of the chain, not of the handshake, which has checks of its own:
                // an authority of the right name with another key.
                rustls::Error::InvalidCertificate(CertificateError::BadSignature) => unknown,
                // Any certificate can call itself an authority. Only one that stands in the
                // owner's file is told to be accepted as it is.
                rustls::Error::InvalidCertificate(CertificateError::Other(other))
                    if is_ca_leaf(other) && !self.own.iter().any(|c| c[..] == end_entity[..]) =>
                {
                    unknown
                }
                _ => error,
            })
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.usual.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.usual.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.usual.supported_verify_schemes()
    }
}

/// The kind is in a box of a crate that `yard` does not name.
fn is_ca_leaf(other: &rustls::OtherError) -> bool {
    format!("{other:?}").contains("CaUsedAsEndEntity")
}

/// TLS 1.3 and 1.2, no certificate of ours, no tickets kept, no key log.
fn config(trust: Trust) -> Result<ClientConfig, rustls::Error> {
    let provider = Arc::new(rustls_graviola::default_provider());
    let builder = ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(rustls::ALL_VERSIONS)?;
    let mut roots = RootCertStore::empty();
    let verifier: Arc<dyn ServerCertVerifier> = match trust {
        Trust::Pinned => Arc::new(Pinned(provider)),
        trust => {
            let own = if let Trust::Authority(certificates) = trust {
                roots.add_parsable_certificates(
                    certificates.iter().cloned().map(CertificateDer::from),
                );
                certificates
            } else {
                roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
                Vec::new()
            };
            // Fails only without a single root.
            let usual = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider)
                .build()
                .map_err(|_| rustls::Error::InvalidCertificate(CertificateError::UnknownIssuer))?;
            Arc::new(Chain { usual, own })
        }
    };
    let mut config = builder
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    config.resumption = Resumption::disabled();
    Ok(config)
}

/// Why a handshake failed. What the server sent is not repeated.
fn why(error: &io::Error) -> TlsFailed {
    match error.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => return TlsFailed::Timeout,
        io::ErrorKind::UnexpectedEof
        | io::ErrorKind::ConnectionReset
        | io::ErrorKind::ConnectionAborted
        | io::ErrorKind::BrokenPipe => return TlsFailed::Closed,
        _ => {}
    }
    let inner = error.get_ref().and_then(|e| e.downcast_ref());
    let Some(rustls::Error::InvalidCertificate(certificate)) = inner else {
        return TlsFailed::Handshake;
    };
    match certificate {
        CertificateError::UnknownIssuer => TlsFailed::UnknownAuthority,
        CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => {
            TlsFailed::WrongName
        }
        CertificateError::Expired
        | CertificateError::ExpiredContext { .. }
        | CertificateError::NotValidYet
        | CertificateError::NotValidYetContext { .. } => TlsFailed::Expired,
        CertificateError::Other(other) if is_ca_leaf(other) => TlsFailed::CaUsedAsEndEntity,
        _ => TlsFailed::Handshake,
    }
}

/// Postgres is asked for TLS before the handshake.
fn ssl_request(stream: &mut dyn Stream) -> Result<(), TlsFailed> {
    stream
        .write_all(&[0, 0, 0, 8, 4, 210, 22, 47])
        .and_then(|()| stream.flush())
        .map_err(|e| why(&e))?;
    // Room for more than the one byte: what follows the `S` before our handshake is not the
    // server's word under TLS, and someone on the way may have put it there.
    let mut answer = [0u8; 64];
    let read = loop {
        match stream.read(&mut answer) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            other => break other.map_err(|e| why(&e))?,
        }
    };
    match &answer[..read] {
        b"S" => Ok(()),
        [b'N', ..] => Err(TlsFailed::NotOffered),
        [] => Err(TlsFailed::Closed),
        _ => Err(TlsFailed::Handshake),
    }
}

/// The handshake with `name`, then `show` with the server's certificate; only `Accepted` returns
/// a stream. Its timeouts are those of `stream`.
pub fn connect(
    mut stream: Box<dyn Stream>,
    name: &str,
    trust: Trust,
    start: Start,
    show: &mut dyn FnMut(&[u8]) -> Result<Shown, Failure>,
) -> Result<Box<dyn Stream>, TlsFailed> {
    usable().map_err(TlsFailed::NoTls)?;
    let config = config(trust).map_err(|e| why(&io::Error::other(e)))?;
    // The zone of a link-local address is the computer's, not the certificate's.
    let name = name.split_once('%').map_or(name, |(address, _)| address);
    let name = ServerName::try_from(name.to_string()).map_err(|_| TlsFailed::WrongName)?;
    if start == Start::Postgres {
        ssl_request(stream.as_mut())?;
    }
    let mut connection =
        ClientConnection::new(Arc::new(config), name).map_err(|_| TlsFailed::Handshake)?;
    // Nothing is written into `connection` here: `rustls` would send it by itself.
    while connection.is_handshaking() || connection.wants_write() {
        connection.complete_io(&mut stream).map_err(|e| why(&e))?;
    }
    let leaf = connection
        .peer_certificates()
        .and_then(|chain| chain.first())
        .ok_or(TlsFailed::Handshake)?;
    match show(leaf.as_ref()).map_err(TlsFailed::NotShown)? {
        Shown::Accepted => Ok(Box::new(StreamOwned::new(connection, stream))),
        refused => Err(TlsFailed::NotAccepted(refused)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    struct Untouched;

    impl Read for Untouched {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            panic!("read")
        }
    }

    impl Write for Untouched {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            panic!("written")
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn an_old_processor_is_a_sentence() {
        OLD_PROCESSOR.set(true);
        let result = connect(
            Box::new(Untouched),
            "db.test",
            Trust::Public,
            Start::Postgres,
            &mut |_| panic!("shown"),
        );
        OLD_PROCESSOR.set(false);
        let Err(TlsFailed::NoTls(why)) = result else {
            panic!("TLS on an old processor");
        };
        assert_eq!(
            why.sentence("thinkpad"),
            "The processor of thinkpad is too old for Switchyard's TLS."
        );
    }
}
