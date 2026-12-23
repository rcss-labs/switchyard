//! What Core reads to watch the agents. Git only reads here: `--no-optional-locks` keeps it from
//! writing the index, and nothing is added, stashed, fetched or checked out.

use super::*;
use sha2::{Digest, Sha256};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;

/// How long one look of a folder may take.
const LOOK: Duration = Duration::from_secs(5);
/// Past either, the changes of a worktree are not read.
const MAX_CHANGES: usize = 8 * 1024 * 1024;
const MAX_CHANGED_PATHS: usize = 2000;
/// What is shown of one file's changes.
const MAX_PATCH: usize = 256 * 1024;

/// A changed file, as what it replaced of the start.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ChangedFile {
    /// Relative to the top of the work tree.
    pub path: String,
    /// Lines of the start, `[from, to]`. Lines added between two are those of the one before.
    pub ranges: Vec<[u32; 2]>,
    /// Those of `ranges` after which lines were only added: nothing of them is replaced.
    #[serde(default)]
    pub inserted: Vec<u32>,
    /// New, deleted, renamed or binary.
    pub whole: bool,
}

/// What a worktree changed since it left its base branch, committed or not.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Changes {
    pub start: String,
    pub files: Vec<ChangedFile>,
}

/// The fixed form of the patches, whatever the owner configured.
const PLAIN: [&str; 4] = [
    "--no-ext-diff",
    "--no-textconv",
    "--no-color",
    "--inter-hunk-context=0",
];

/// `@@ -a,b +c,d @@`: the lines of the start.
fn replaced(header: &[u8]) -> Option<([u32; 2], bool)> {
    let old = header.strip_prefix(b"@@ -")?.split(|b| *b == b' ').next()?;
    let mut numbers = std::str::from_utf8(old).ok()?.split(',');
    let from: u32 = numbers.next()?.parse().ok()?;
    let count: u32 = numbers.next().map_or(Ok(1), str::parse).ok()?;
    Some(([from, from + count.saturating_sub(1)], count == 0))
}

/// The output of `diff --raw -z -p`.
fn changed_files(out: &[u8]) -> Vec<ChangedFile> {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let mut rest = out;
    let mut field = || {
        let end = rest.iter().position(|b| *b == 0)?;
        let (field, after) = rest.split_at(end);
        rest = &after[1..];
        Some(field)
    };
    // The records, and for each how many sections of the patch are its own.
    let mut records: Vec<(Vec<ChangedFile>, usize)> = Vec::new();
    while let Some(meta) = field().filter(|m| m.starts_with(b":")) {
        let status = meta.rsplit(|b| *b == b' ').next().and_then(|s| s.first());
        let renamed = matches!(status, Some(b'R' | b'C'));
        let mut files = Vec::new();
        for _ in 0..if renamed { 2 } else { 1 } {
            let Some(path) = field() else { break };
            files.push(ChangedFile {
                path: text(path),
                ranges: Vec::new(),
                inserted: Vec::new(),
                whole: renamed || matches!(status, Some(b'A' | b'D' | b'T')),
            });
        }
        // A change of type is a removal and an addition.
        records.push((files, if status == Some(&b'T') { 2 } else { 1 }));
    }
    let owners: Vec<usize> = records
        .iter()
        .enumerate()
        .flat_map(|(at, (_, sections))| std::iter::repeat_n(at, *sections))
        .collect();
    let mut sections = owners.into_iter();
    let mut of = None;
    for line in rest.split(|b| *b == b'\n') {
        if line.starts_with(b"diff --git ") {
            of = sections.next();
            continue;
        }
        let Some(files) = of.and_then(|at| records.get_mut(at)) else {
            continue;
        };
        for file in &mut files.0 {
            if line.starts_with(b"Binary files ") {
                file.whole = true;
            } else if let Some((range, only_added)) = replaced(line) {
                file.ranges.push(range);
                if only_added {
                    file.inserted.push(range[0]);
                }
            }
        }
    }
    records.into_iter().flat_map(|(files, _)| files).collect()
}

/// One entry of `status --porcelain=v2 -z`.
pub(super) struct Entry<'a> {
    pub untracked: bool,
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
            found.push(Entry {
                untracked: record[0] == b'?',
                path,
            });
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

    /// The changes of the worktree at `path` since it left `base_branch`. None when they are
    /// too much to read.
    pub fn changed_lines(&self, path: &Path, base_branch: &str) -> Result<Option<Changes>> {
        let top = self.top_of(path)?;
        let commit = |name: &str| self.commit_of(&top, name);
        let start = match (commit(base_branch), commit("HEAD")) {
            (Some(base), Some(head)) => {
                let found = self.read_only(&top, &["merge-base", &base, &head])?;
                String::from_utf8_lossy(&found).trim().to_string()
            }
            _ => {
                return Err(invalid(
                    "base branch",
                    format!("{base_branch} is not there"),
                ))
            }
        };
        let mut cmd = self.command(&top);
        cmd.args(["--no-optional-locks", "diff"])
            .args(PLAIN)
            .args(["-U0", "-M", "--raw", "-z", "-p", &start, "--"]);
        let out = run_bounded(cmd, MAX_CHANGES, QUICK)?;
        if out.over_cap {
            return Ok(None);
        }
        if out.code != 0 {
            return Err(WorkspaceError::Command {
                program: "git diff".into(),
                message: String::from_utf8_lossy(&out.stderr).trim().to_string(),
            });
        }
        let mut files = changed_files(&out.stdout);
        let args = ["status", "--porcelain=v2", "-z", "--untracked-files=all"];
        let status = self.read_only(&top, &args)?;
        let new = entries(&status).into_iter().filter(|e| e.untracked);
        files.extend(new.map(|e| ChangedFile {
            path: String::from_utf8_lossy(e.path).into_owned(),
            ranges: Vec::new(),
            inserted: Vec::new(),
            whole: true,
        }));
        Ok((files.len() <= MAX_CHANGED_PATHS).then_some(Changes { start, files }))
    }

    /// The files that differ between two commits.
    pub fn changed_between(&self, path: &Path, from: &str, to: &str) -> Result<Vec<String>> {
        let args = ["diff", "--name-only", "--no-renames", "-z", from, to, "--"];
        let out = self.read_only(path, &args)?;
        let names = out.split(|b| *b == 0).filter(|n| !n.is_empty());
        Ok(names
            .map(|n| String::from_utf8_lossy(n).into_owned())
            .collect())
    }

    /// The patch of one file of the worktree against `start`, and whether it was cut.
    pub fn file_patch(&self, path: &Path, start: &str, file: &str) -> Result<(String, bool)> {
        let top = self.top_of(path)?;
        let patch = |args: &[&str], ok: &[i32]| -> Result<Out> {
            let mut all = vec!["--no-optional-locks", "--literal-pathspecs", "diff"];
            all.extend(PLAIN);
            all.extend(args);
            self.output(&top, &all, ok, QUICK)
        };
        let mut out = patch(&[start, "--", file], &[])?;
        let is_file = || fs::symlink_metadata(top.join(file)).is_ok_and(|m| m.is_file());
        // Untracked: `diff` does not see it. A pipe or a device would never end.
        if out.stdout.is_empty() && is_file() {
            let tracked = ["ls-files", "--error-unmatch", "--", file];
            if self.read_only(&top, &tracked).is_err() {
                out = patch(&["--no-index", "--", "/dev/null", file], &[1])?;
            }
        }
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        let cut = out.over_cap || text.len() > MAX_PATCH;
        if text.len() > MAX_PATCH {
            let mut at = MAX_PATCH;
            while !text.is_char_boundary(at) {
                at -= 1;
            }
            text.truncate(at);
        }
        Ok((text, cut))
    }

    fn top_of(&self, path: &Path) -> Result<PathBuf> {
        let out = self.read_only(path, &["rev-parse", "--show-toplevel"])?;
        Ok(PathBuf::from(std::ffi::OsStr::from_bytes(
            out.trim_ascii_end(),
        )))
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
