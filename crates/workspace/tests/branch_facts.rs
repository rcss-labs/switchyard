//! Where the branch of a folder stands. Real git repositories in temporary folders.

use std::path::{Path, PathBuf};
use std::process::Command;
use switchyard_workspace::git::Git;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn commit(dir: &Path, name: &str) {
    std::fs::write(dir.join(name), name).unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", name]);
}

/// A clone on `main` of a remote with one commit.
fn clone(tmp: &Path) -> PathBuf {
    git(tmp, &["init", "-q", "--bare", "-b", "main", "remote.git"]);
    git(tmp, &["clone", "-q", "remote.git", "shop"]);
    let repo = tmp.join("shop");
    git(&repo, &["checkout", "-q", "-B", "main"]);
    commit(&repo, "one");
    git(&repo, &["push", "-q", "origin", "main"]);
    repo
}

#[test]
fn ahead_and_behind_against_the_fetched_base() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = clone(tmp.path());
    git(&repo, &["checkout", "-q", "-b", "feat"]);
    commit(&repo, "mine");
    git(&repo, &["push", "-q", "origin", "feat"]);
    commit(&repo, "more");
    git(&repo, &["checkout", "-q", "main"]);
    commit(&repo, "theirs");
    git(&repo, &["push", "-q", "origin", "main"]);
    git(&repo, &["fetch", "-q"]);
    git(&repo, &["checkout", "-q", "feat"]);
    std::fs::write(repo.join("mine"), "other").unwrap();
    std::fs::write(repo.join("new"), "x").unwrap();
    let facts = Git::new(Default::default())
        .branch_facts(&repo, true)
        .unwrap();
    assert_eq!(facts.branch.as_deref(), Some("feat"));
    assert_eq!(facts.base.as_deref(), Some("main"));
    assert_eq!((facts.ahead, facts.behind), (Some(2), Some(1)));
    assert_eq!((facts.has_remote, facts.unpushed), (true, Some(1)));
    assert_eq!((facts.changed, facts.untracked), (Some(1), Some(1)));
    assert_eq!(facts.last_commit.unwrap().0, "more");
    assert!(facts.fetched_at.is_some());
}

#[test]
fn a_branch_without_remote_is_not_pushed_at_all() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = clone(tmp.path());
    git(&repo, &["checkout", "-q", "-b", "feat"]);
    commit(&repo, "mine");
    let facts = Git::new(Default::default())
        .branch_facts(&repo, false)
        .unwrap();
    assert_eq!((facts.has_remote, facts.unpushed), (false, None));
    // Without a base, as for a scratch folder, nothing is compared.
    assert_eq!((facts.base, facts.ahead, facts.behind), (None, None, None));
}

#[test]
fn a_detached_head_names_its_commit() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = clone(tmp.path());
    commit(&repo, "two");
    git(&repo, &["checkout", "-q", "--detach", "HEAD~1"]);
    let head = git(&repo, &["rev-parse", "--short", "HEAD"]);
    let facts = Git::new(Default::default())
        .branch_facts(&repo, true)
        .unwrap();
    assert_eq!((facts.branch, facts.head), (None, Some(head)));
    assert_eq!(facts.in_progress, None);
    assert!(Git::new(Default::default())
        .branch_facts(tmp.path(), true)
        .is_none());
}

#[test]
fn looking_leaves_the_index_byte_identical() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = clone(tmp.path());
    // A file whose time changed makes a plain `git status` write the index anew.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    std::fs::write(repo.join("one"), "one").unwrap();
    let before = std::fs::read(repo.join(".git/index")).unwrap();
    Git::new(Default::default())
        .branch_facts(&repo, true)
        .unwrap();
    assert_eq!(std::fs::read(repo.join(".git/index")).unwrap(), before);
}
