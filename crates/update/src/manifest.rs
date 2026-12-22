//! The signed release list.

use crate::{UpdateError, Version};
use base64::Engine as _;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Far more than a real list needs; a larger one is refused before it is parsed.
pub const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
pub const MAX_PACKAGE_BYTES: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub version: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub published_at: Option<DateTime<Utc>>,
    pub packages: Vec<Package>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Package {
    /// `macos-arm64`, `linux-gnome-amd64`, ... (see [`crate::target`]).
    pub target: String,
    /// File name on the release page.
    pub file: String,
    pub size: u64,
    /// Lowercase hex.
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PublicKey(Vec<u8>);

impl PublicKey {
    pub fn from_base64(text: &str) -> Result<Self, UpdateError> {
        base64::engine::general_purpose::STANDARD
            .decode(text.trim())
            .ok()
            .filter(|k| k.len() == 32)
            .map(Self)
            .ok_or_else(|| UpdateError::Unsupported("the built-in release key is not valid".into()))
    }

    /// The key this program was built with.
    pub fn built_in() -> Result<Self, UpdateError> {
        Self::from_base64(crate::PUBLIC_KEY)
    }
}

impl Manifest {
    /// Parses only after the signature over the exact bytes was checked.
    pub fn verify(bytes: &[u8], signature: &[u8], key: &PublicKey) -> Result<Self, UpdateError> {
        ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, &key.0)
            .verify(bytes, signature)
            .map_err(|_| UpdateError::BadSignature)?;
        let manifest: Manifest =
            serde_json::from_slice(bytes).map_err(|e| UpdateError::BadManifest(e.to_string()))?;
        manifest.version()?;
        for p in &manifest.packages {
            p.check()?;
        }
        Ok(manifest)
    }

    pub fn version(&self) -> Result<Version, UpdateError> {
        self.version.parse().map_err(UpdateError::BadManifest)
    }

    pub fn package(&self, target: &str) -> Result<&Package, UpdateError> {
        self.packages
            .iter()
            .find(|p| p.target == target)
            .ok_or_else(|| UpdateError::NoPackage(target.into()))
    }

    /// An old list has a good signature too, so installing one again must be refused here.
    pub fn require_newer_than(&self, installed: &str) -> Result<Version, UpdateError> {
        let offered = self.version()?;
        let current: Version = installed.parse().map_err(UpdateError::BadManifest)?;
        if offered > current {
            Ok(offered)
        } else {
            Err(UpdateError::NotNewer {
                offered: offered.to_string(),
                installed: installed.into(),
            })
        }
    }
}

impl Package {
    fn check(&self) -> Result<(), UpdateError> {
        let name_ok = !self.file.is_empty()
            && self.file.len() <= 128
            && !self.file.starts_with(['.', '-'])
            && self
                .file
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
        let hash_ok = self.sha256.len() == 64
            && self
                .sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        let size_ok = self.size > 0 && self.size <= MAX_PACKAGE_BYTES;
        if name_ok && hash_ok && size_ok {
            Ok(())
        } else {
            Err(UpdateError::BadManifest(format!(
                "the package for {:?} is not described properly",
                self.target
            )))
        }
    }
}

/// Hashes a package while it is written, so what is checked is what was stored.
pub struct PackageCheck {
    hash: ring::digest::Context,
    seen: u64,
    size: u64,
    sha256: String,
}

impl PackageCheck {
    pub fn new(package: &Package) -> Self {
        Self {
            hash: ring::digest::Context::new(&ring::digest::SHA256),
            seen: 0,
            size: package.size,
            sha256: package.sha256.clone(),
        }
    }

    /// Fails as soon as there is more data than the list says.
    pub fn update(&mut self, chunk: &[u8]) -> Result<(), UpdateError> {
        self.seen += chunk.len() as u64;
        if self.seen > self.size {
            return Err(UpdateError::WrongPackage);
        }
        self.hash.update(chunk);
        Ok(())
    }

    pub fn seen(&self) -> u64 {
        self.seen
    }

    pub fn finish(self) -> Result<(), UpdateError> {
        let hex: String = self
            .hash
            .finish()
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if self.seen == self.size && hex == self.sha256 {
            Ok(())
        } else {
            Err(UpdateError::WrongPackage)
        }
    }
}
