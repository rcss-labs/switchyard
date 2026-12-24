//! Where the branch of a folder stands, for "Branches". Nothing is changed by looking; `fetch` is
//! the owner's button.

use crate::git::{Git, TOOK_TOO_LONG};
use crate::WorkspaceError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

/// All that is asked of one folder.
const FOLDER_LIMIT: Duration = Duration::from_secs(4);
/// A fetch of a large repository over a slow line.
const FETCH_LIMIT: Duration = Duration::from_secs(120);

/// What cannot be told is `None`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchFacts {
    pub branch: Option<String>,
    pub head: Option<String>,
    /// The repository's default branch.
    pub base: Option<String>,
    pub ahead: Option<u32>,
    pub behind: Option<u32>,
    pub unpushed: Option<u32>,
    pub has_remote: bool,
    pub changed: Option<u32>,
    pub untracked: Option<u32>,
    pub in_progress: Option<String>,
    /// First line of its message, and when.
    pub last_commit: Option<(String, DateTime<Utc>)>,
    pub fetched_at: Option<DateTime<Utc>>,
    /// Git did not say all of it in time.
    #[serde(default)]
    pub late: bool,
}

/// What `git status` says of the branch and the files.
#[derive(Default)]
struct Status {
    branch: Option<String>,
    upstream: Option<String>,
    /// Commits that the upstream does not have; only while the upstream is there.
    ahead_of_upstream: Option<u32>,
    changed: u32,
    untracked: u32,
}

fn status_of(entries: impl IntoIterator<Item = String>) -> Status {
    let mut status = Status::default();
    let mut entries = entries.into_iter();
    while let Some(entry) = entries.next() {
        match entry.split_once(' ') {
            Some(("#", header)) => {
                let (name, value) = header.split_once(' ').unwrap_or((header, ""));
                match name {
                    "branch.head" if value != "(detached)" => status.branch = Some(value.into()),
                    "branch.upstream" => status.upstream = Some(value.into()),
                    "branch.ab" => {
                        let ahead = value.split(' ').next().and_then(|a| a.strip_prefix('+'));
                        status.ahead_of_upstream = ahead.and_then(|a| a.parse().ok());
                    }
                    _ => {}
                }
            }
            Some(("?", _)) => status.untracked += 1,
            Some(("1" | "u", _)) => status.changed += 1,
            Some(("2", _)) => {
                status.changed += 1;
                // The name it had follows.
                entries.next();
            }
            _ => {}
        }
    }
    status
}

impl Git {
    /// `None`: not a folder of a git work tree. `with_base`: compare with the default branch.
    /// Ends within [`FOLDER_LIMIT`], with what git has said by then.
    pub fn branch_facts(&self, path: &Path, with_base: bool) -> Option<BranchFacts> {
        let until = Instant::now() + FOLDER_LIMIT;
        let out = |args: &[&str]| {
            let left = until.saturating_duration_since(Instant::now());
            self.output(path, args, &[], left)
        };
        let said = |args: &[&str]| {
            let text = out(args).ok().filter(|o| !o.over_cap)?.text();
            Some(text).filter(|t| !t.is_empty())
        };
        let count = |range: &str| said(&["rev-list", "--count", range])?.parse().ok();

        let status = [
            "--no-optional-locks",
            "status",
            "--porcelain=v2",
            "--branch",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ];
        let listed = match out(&status) {
            Ok(listed) => listed,
            Err(WorkspaceError::Command { message, .. }) if message == TOOK_TOO_LONG => {
                return Some(BranchFacts {
                    late: true,
                    ..Default::default()
                })
            }
            Err(_) => return None,
        };
        let complete = !listed.over_cap;
        let entries = listed.stdout.split(|b| *b == 0).filter(|e| !e.is_empty());
        let status = status_of(entries.map(|e| String::from_utf8_lossy(e).into_owned()));
        let mut facts = BranchFacts {
            branch: status.branch.clone(),
            changed: complete.then_some(status.changed),
            untracked: complete.then_some(status.untracked),
            ..Default::default()
        };

        // The folder of this work tree, and the one that all of the repository's share.
        let folders = said(&["rev-parse", "--absolute-git-dir", "--git-common-dir"]);
        let folders: Vec<_> = folders
            .iter()
            .flat_map(|said| said.lines().map(|line| path.join(line)))
            .collect();
        if let Some(own) = folders.first() {
            let open = [
                ("rebase-merge", "rebase"),
                ("rebase-apply", "rebase"),
                ("MERGE_HEAD", "merge"),
                ("CHERRY_PICK_HEAD", "cherry-pick"),
                ("REVERT_HEAD", "revert"),
                ("BISECT_LOG", "bisect"),
            ];
            let found = open.iter().find(|(file, _)| own.join(file).exists());
            facts.in_progress = found.map(|(_, what)| format!("a {what} is not finished"));
            // During a rebase HEAD is on no branch.
            if facts.branch.is_none() {
                facts.branch = ["rebase-merge", "rebase-apply"].iter().find_map(|folder| {
                    let name = std::fs::read_to_string(own.join(folder).join("head-name")).ok()?;
                    Some(name.trim().strip_prefix("refs/heads/")?.to_string())
                });
            }
        }
        // `git fetch` writes into the folder of the work tree it was run in.
        facts.fetched_at = folders
            .iter()
            .filter_map(|folder| {
                std::fs::metadata(folder.join("FETCH_HEAD"))
                    .ok()?
                    .modified()
                    .ok()
            })
            .max()
            .map(DateTime::from);

        let refs = said(&[
            "for-each-ref",
            "--format=%(refname)%00%(symref)",
            "refs/heads",
            "refs/remotes/origin",
        ])
        .unwrap_or_default();
        let refs: HashMap<&str, &str> = refs
            .lines()
            .filter_map(|line| line.split_once('\0'))
            .collect();
        let there = |name: String| refs.contains_key(name.as_str()).then_some(name);
        let local = |name: &str| there(format!("refs/heads/{name}"));
        let remote = |name: &str| there(format!("refs/remotes/origin/{name}"));

        if with_base {
            // As `origin/HEAD` names it, or the usual one, or what is checked out.
            let named = refs
                .get("refs/remotes/origin/HEAD")
                .and_then(|to| to.strip_prefix("refs/remotes/origin/"))
                .filter(|name| remote(name).is_some());
            let usual = ["main", "master"]
                .into_iter()
                .find(|n| remote(n).is_some() || local(n).is_some());
            let name = named.or(usual).or(status.branch.as_deref());
            let base = name.and_then(|name| Some((name, remote(name).or_else(|| local(name))?)));
            if let Some((name, rev)) = base {
                facts.base = Some(name.to_string());
                let range = format!("{rev}...HEAD");
                if let Some(both) = said(&["rev-list", "--left-right", "--count", &range]) {
                    let mut both = both.split_whitespace().map(|n| n.parse().ok());
                    (facts.behind, facts.ahead) = (both.next().flatten(), both.next().flatten());
                }
            }
        }

        if let Some(branch) = &facts.branch {
            // An upstream of another name, such as `origin/main`, is not this branch there.
            let own_upstream = status
                .upstream
                .as_deref()
                .is_some_and(|up| up.ends_with(&format!("/{branch}")));
            let upstream = status.ahead_of_upstream.filter(|_| own_upstream);
            let origin = remote(branch);
            facts.has_remote = upstream.is_some() || origin.is_some();
            // During a rebase HEAD says nothing of what was pushed.
            if status.branch.is_some() {
                facts.unpushed =
                    upstream.or_else(|| origin.and_then(|rev| count(&format!("{rev}..HEAD"))));
            }
        }

        let log = said(&[
            "log",
            "-1",
            "--no-show-signature",
            "--format=%h%x00%cI%x00%s",
        ]);
        if let Some(line) = log {
            let mut parts = line.splitn(3, '\0');
            facts.head = parts.next().map(str::to_string);
            facts.last_commit = parts.next().zip(parts.next()).and_then(|(at, subject)| {
                let at = DateTime::parse_from_rfc3339(at).ok()?.with_timezone(&Utc);
                Some((subject.to_string(), at))
            });
        }
        facts.late = Instant::now() >= until;
        Some(facts)
    }

    /// The files git tracks, relative to `path`. `under`: only those that stand directly in one
    /// of these folders (`""`: the top); none: all. `None` when git cannot say all of them.
    pub fn tracked_files(&self, path: &Path, under: &[String]) -> Option<Vec<String>> {
        let near: Vec<String> = under
            .iter()
            .map(|folder| match folder.as_str() {
                "" => ":(glob)*".to_string(),
                folder => format!(":(glob){}/*", escaped(folder)),
            })
            .collect();
        let mut args = vec!["ls-files", "-z", "--"];
        args.extend(near.iter().map(String::as_str));
        self.listing(path, &args).ok()
    }

    /// `git fetch --prune`. The error is git's first line, without what an address holds of a
    /// login.
    pub fn fetch(&self, repo: &Path) -> std::result::Result<(), String> {
        let args = ["fetch", "--prune", "--quiet"];
        match self.output(repo, &args, &[], FETCH_LIMIT) {
            Ok(_) => Ok(()),
            Err(e) => Err(without_logins(&e.to_string())),
        }
    }
}

/// A folder name as a pattern that stands for itself.
fn escaped(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if matches!(c, '*' | '?' | '[' | ']' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn without_logins(said: &str) -> String {
    let line = said
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or_default();
    let words: Vec<String> = line
        .split(' ')
        .map(|word| match (word.find("://"), word.rfind('@')) {
            (Some(scheme), Some(at)) if at > scheme => {
                format!("{}{}", &word[..scheme + 3], &word[at + 1..])
            }
            _ => word.to_string(),
        })
        .collect();
    words.join(" ").chars().take(200).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_login_in_an_address_is_not_said() {
        let said = "fatal: unable to access 'https://sam:MARKER@example.com/a.git/': no\nmore";
        assert_eq!(
            super::without_logins(said),
            "fatal: unable to access 'https://example.com/a.git/': no"
        );
    }
}
