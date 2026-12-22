//! The size of a session's folder: allocated blocks, symlinks not followed, bounded in time.

use std::collections::HashSet;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::{Duration, Instant};

/// How much of a folder is allocated on disk, or `None` when it could not be counted within
/// `limit` (a huge tree must not keep Core busy).
pub fn folder_bytes(root: &Path, limit: Duration) -> Option<u64> {
    let deadline = Instant::now() + limit;
    let mut total = 0u64;
    let mut linked: HashSet<(u64, u64)> = HashSet::new();
    let mut stack = vec![root.to_path_buf()];
    let mut seen = 0u32;
    let top = std::fs::symlink_metadata(root).ok()?;
    if !top.is_dir() {
        return None;
    }
    total += top.blocks() * 512;
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            seen += 1;
            if seen & 255 == 0 && Instant::now() > deadline {
                return None;
            }
            let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if meta.nlink() > 1 && !meta.is_dir() && !linked.insert((meta.dev(), meta.ino())) {
                continue;
            }
            total += meta.blocks() * 512;
            if meta.is_dir() {
                stack.push(entry.path());
            }
        }
    }
    (Instant::now() <= deadline).then_some(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_allocated_blocks_of_files_below_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("sub/a.bin"), vec![1u8; 300_000]).unwrap();
        std::fs::write(dir.path().join("b.bin"), vec![1u8; 100_000]).unwrap();
        let size = folder_bytes(dir.path(), Duration::from_secs(5)).unwrap();
        assert!(size >= 400_000, "{size}");
        assert!(size < 400_000 + 200_000, "{size}");
    }

    #[test]
    fn a_symlink_is_not_followed_and_a_hard_link_counts_once() {
        let big = tempfile::tempdir().unwrap();
        std::fs::write(big.path().join("huge.bin"), vec![1u8; 2_000_000]).unwrap();
        let dir = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(big.path(), dir.path().join("link")).unwrap();
        std::fs::write(dir.path().join("f"), vec![1u8; 200_000]).unwrap();
        std::fs::hard_link(dir.path().join("f"), dir.path().join("g")).unwrap();
        let size = folder_bytes(dir.path(), Duration::from_secs(5)).unwrap();
        assert!(size < 600_000, "{size}");
        assert!(size >= 200_000, "{size}");
    }

    #[test]
    fn a_missing_folder_or_an_exhausted_time_limit_is_none() {
        assert_eq!(
            folder_bytes(Path::new("/nonexistent-switchyard"), Duration::from_secs(1)),
            None
        );
        let dir = tempfile::tempdir().unwrap();
        for i in 0..600 {
            std::fs::write(dir.path().join(format!("f{i}")), b"x").unwrap();
        }
        assert_eq!(folder_bytes(dir.path(), Duration::ZERO), None);
    }
}
