//! Releases that Switchyard may install, and the helper that installs them as root.
//!
//! A release carries `update.json` (the [`Manifest`]) and `update.json.sig`, an Ed25519 signature
//! made by the release workflow. Everything else follows from that signature: the manifest names
//! each package with its SHA-256, so neither the download host nor the network is trusted.
//!
//! Core checks the signature and the package before it asks the owner. The helper runs as root and
//! checks both again on its own copy, because Core's files belong to the owner's account and any
//! program of theirs could swap them after Core looked.

pub mod install;
pub mod manifest;
pub mod target;
pub mod version;

pub use manifest::{Manifest, Package, PublicKey};
pub use version::Version;

/// Where releases are published. A fork sets its own at build time, together with its own key.
pub const RELEASES_URL: &str = match option_env!("SWITCHYARD_UPDATE_URL") {
    Some(url) => url,
    None => "https://github.com/rcss-labs/switchyard/releases",
};

/// Base64 of the 32-byte Ed25519 key that signs releases. Read at build time only: a setting that
/// could change it on a running system would let any program choose who signs updates.
pub const PUBLIC_KEY: &str = match option_env!("SWITCHYARD_UPDATE_PUBLIC_KEY") {
    Some(key) => key,
    None => include_str!("../release-key.pub"),
};

pub const MANIFEST_FILE: &str = "update.json";
pub const SIGNATURE_FILE: &str = "update.json.sig";

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("the release list is not signed by Switchyard's release key")]
    BadSignature,
    #[error("the release list cannot be read: {0}")]
    BadManifest(String),
    #[error("the downloaded package is not the one that was released")]
    WrongPackage,
    #[error("version {offered} is not newer than the installed {installed}")]
    NotNewer { offered: String, installed: String },
    #[error("this release has no package for this system ({0})")]
    NoPackage(String),
    #[error("{0}")]
    Unsupported(String),
    #[error("{what}: {source}")]
    Io {
        what: String,
        source: std::io::Error,
    },
    #[error("the system installer failed ({0})")]
    Installer(String),
}

pub(crate) fn io(what: impl Into<String>) -> impl FnOnce(std::io::Error) -> UpdateError {
    let what = what.into();
    move |source| UpdateError::Io { what, source }
}
