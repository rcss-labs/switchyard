//! What Core reads to watch the agents. Git only reads here: `--no-optional-locks` keeps it from
//! writing the index, and nothing is added, stashed, fetched or checked out.

use super::*;
use sha2::{Digest, Sha256};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;

/// How long one look of a folder may take.
const LOOK: Duration = Duration::from_secs(5);

/// One entry of `status --porcelain=v2 -z`.
pub(super) struct Entry<'a> {
    /// Relative to the top of the work tree.
    pub path: &'a [u8],
}

pub(super) fn entries(status: &[u8]) -> Vec<Entry<'_>> {
    let mut records = status.split(|b| *b == 0).filter(|r| !r.is_empty());
    let mut found = Vec::new();
    while let Some(record) = records.next() {
        // How many space-separated fields stand before the path.
        let before = match record.first() {
            Some(b'1') => 8,
            Some(b'2') => 9,
            Some(b'u') => 10,
            Some(b'?') => 1,
            _ => continue,
        };
        let path = record.splitn(before + 1, |b| *b == b' ').nth(before);
        if record.first() == Some(&b'2') {
            // Where it was renamed from is a record of its own.
            records.next();
        }
        if let Some(path) = path {
            found.push(Entry { path });
        }
    }
    found
}

impl Git {
    fn read_only(&self, dir: &Path, args: &[&str]) -> Result<Vec<u8>> {
        let mut all = vec!["--no-optional-locks"];
        all.extend_from_slice(args);
        Ok(self.output(dir, &all, &[], LOOK)?.stdout)
    }

    /// A short value that changes when a file of the folder changes or a commit is made.
    /// None for a folder that is no git work tree.
    pub fn folder_mark(&self, path: &Path) -> Result<Option<String>> {
        let top = match self.read_only(path, &["rev-parse", "--show-toplevel"]) {
            Ok(out) => PathBuf::from(std::ffi::OsStr::from_bytes(out.trim_ascii_end())),
            Err(WorkspaceError::Command { message, .. }) if message.contains("not a git") => {
                return Ok(None)
            }
            Err(e) => return Err(e),
        };
        // A repository without a commit has no HEAD.
        let head = self
            .read_only(&top, &["rev-parse", "-q", "--verify", "HEAD"])
            .unwrap_or_default();
        let args = ["status", "--porcelain=v2", "-z", "--untracked-files=all"];
        let status = self.read_only(&top, &args)?;
        let mut hash = Sha256::new();
        hash.update(&head);
        hash.update(&status);
        for entry in entries(&status) {
            let file = top.join(std::ffi::OsStr::from_bytes(entry.path));
            if let Ok(m) = fs::symlink_metadata(file) {
                for n in [m.len() as i64, m.mtime(), m.mtime_nsec()] {
                    hash.update(n.to_le_bytes());
                }
            }
        }
        Ok(Some(
            hash.finalize().iter().map(|b| format!("{b:02x}")).collect(),
        ))
    }
}
