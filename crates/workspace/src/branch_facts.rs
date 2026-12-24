//! Where the branch of a folder stands, for "Branches". Nothing is changed by looking; `fetch` is
//! the owner's button.

use crate::git::Git;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Duration;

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
}

impl Git {
    /// `None`: not a folder of a git work tree. `with_base`: compare with the default branch.
    pub fn branch_facts(&self, path: &Path, with_base: bool) -> Option<BranchFacts> {
        let inside = self.run(path, &["rev-parse", "--is-inside-work-tree"]);
        if inside.ok().as_deref() != Some("true") {
            return None;
        }
        let said = |args: &[&str]| self.run(path, args).ok().filter(|s| !s.is_empty());
        let count = |range: &str| said(&["rev-list", "--count", range])?.parse().ok();
        let mut facts = BranchFacts {
            branch: said(&["symbolic-ref", "--quiet", "--short", "HEAD"]),
            head: said(&["rev-parse", "--verify", "--quiet", "--short", "HEAD"]),
            ..Default::default()
        };

        if with_base {
            facts.base = self.base_of(path).map(|b| b.name);
        }
        let base = facts.base.as_ref().and_then(|name| {
            [
                format!("refs/remotes/origin/{name}"),
                format!("refs/heads/{name}"),
            ]
            .into_iter()
            .find(|rev| self.commit_of(path, rev).is_some())
        });
        if let Some(base) = base {
            let range = format!("{base}...HEAD");
            if let Some(both) = said(&["rev-list", "--left-right", "--count", &range]) {
                let mut both = both.split_whitespace().map(|n| n.parse().ok());
                (facts.behind, facts.ahead) = (both.next().flatten(), both.next().flatten());
            }
        }

        if let Some(branch) = &facts.branch {
            let remote = [
                "@{upstream}".to_string(),
                format!("refs/remotes/origin/{branch}"),
            ]
            .into_iter()
            .filter_map(|rev| self.commit_of(path, &rev))
            .next();
            facts.has_remote = remote.is_some();
            facts.unpushed = remote.and_then(|sha| count(&format!("{sha}..HEAD")));
        }

        if let Ok((changed, untracked)) = self.change_counts(path) {
            (facts.changed, facts.untracked) = (Some(changed), Some(untracked));
        }
        let git_dir = said(&["rev-parse", "--absolute-git-dir"]);
        facts.in_progress = git_dir.and_then(|dir| {
            let open = [
                ("rebase-merge", "rebase"),
                ("rebase-apply", "rebase"),
                ("MERGE_HEAD", "merge"),
                ("CHERRY_PICK_HEAD", "cherry-pick"),
                ("REVERT_HEAD", "revert"),
                ("BISECT_LOG", "bisect"),
            ];
            let dir = Path::new(&dir);
            let (_, what) = open.iter().find(|(file, _)| dir.join(file).exists())?;
            Some(format!("a {what} is not finished"))
        });
        facts.last_commit = said(&["log", "-1", "--no-show-signature", "--format=%cI%x00%s"])
            .and_then(|line| {
                let (at, subject) = line.split_once('\0')?;
                let at = DateTime::parse_from_rfc3339(at).ok()?.with_timezone(&Utc);
                Some((subject.to_string(), at))
            });
        facts.fetched_at = said(&["rev-parse", "--git-path", "FETCH_HEAD"])
            .and_then(|file| std::fs::metadata(path.join(file)).ok()?.modified().ok())
            .map(DateTime::from);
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
