//! Attack tests. Each plants something that makes git run a program and uses a
//! marker file as proof of execution. A "control" step first runs plain git to
//! prove the plant really executes, so a passing test means our code stopped it.

use crate::git::*;
use crate::safegit::{Checkout, RemoteUrl};
use crate::tmux::{NewSession, Tmux};
use crate::WorkspaceError;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

fn plain(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn repo(dir: &Path) -> PathBuf {
    let repo = dir.join("repo");
    fs::create_dir(&repo).unwrap();
    plain(&repo, &["init", "-q", "--initial-branch=main"]);
    fs::write(repo.join("a.txt"), "one\n").unwrap();
    plain(&repo, &["add", "."]);
    plain(&repo, &["commit", "-q", "-m", "init"]);
    fs::canonicalize(repo).unwrap()
}

fn executable(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// An executable script that creates `marker` when run.
fn marker_script(dir: &Path, name: &str, marker: &Path) -> PathBuf {
    let path = dir.join(name);
    executable(
        &path,
        &format!("#!/bin/sh\ntouch '{}'\nexit 0\n", marker.display()),
    );
    path
}

fn gone(marker: &Path) {
    let _ = fs::remove_file(marker);
}

fn expect_unsafe(result: crate::Result<impl std::fmt::Debug>, key: &str, secret_value: &str) {
    match result {
        Err(e @ WorkspaceError::UnsafeRepository { .. }) => {
            let text = e.to_string();
            assert!(text.contains(key), "{text} should name {key}");
            assert!(
                !text.contains(secret_value),
                "error leaked a config value: {text}"
            );
        }
        other => panic!("expected UnsafeRepository for {key}, got {other:?}"),
    }
}

struct World {
    tmp: TempDir,
    repo: PathBuf,
    checkout: Checkout,
    marker: PathBuf,
}

fn world() -> World {
    let tmp = TempDir::new().unwrap();
    let repo = repo(tmp.path());
    let checkout = create_worktree_checkout(&repo, &tmp.path().join("wt"), "work", "main").unwrap();
    let marker = tmp.path().join("PWNED");
    World {
        tmp,
        repo,
        checkout,
        marker,
    }
}

/// Edits the shared repo config from outside the repository, so a planted
/// `core.worktree` cannot make git fail before it can be unset again.
fn edit_repo_config(w: &World, args: &[&str]) {
    let file = w.repo.join(".git/config");
    let mut full = vec!["config", "--file", file.to_str().unwrap()];
    full.extend_from_slice(&args[1..]);
    plain(w.tmp.path(), &full);
}

// ------------------------------------------------------------ config execution

#[test]
fn core_fsmonitor_in_repo_config_never_runs_in_dirty_check_or_diff() {
    let w = world();
    let script = marker_script(w.tmp.path(), "fsm.sh", &w.marker);
    plain(
        &w.repo,
        &["config", "core.fsmonitor", script.to_str().unwrap()],
    );
    plain(&w.checkout.path, &["status", "--porcelain"]);
    assert!(
        w.marker.exists(),
        "control: plain git must run the planted fsmonitor"
    );
    gone(&w.marker);

    fs::write(w.checkout.path.join("a.txt"), "changed\n").unwrap();
    assert!(is_dirty(&w.checkout.path).unwrap());
    assert!(diff_vs_base(&w.checkout.path, "main")
        .unwrap()
        .patch
        .contains("+changed"));
    assert!(is_dirty_checkout(&w.checkout).unwrap());
    assert!(!w.marker.exists(), "fsmonitor ran as the daemon");
}

#[test]
fn command_line_overrides_stop_fsmonitor_even_if_the_config_scan_were_bypassed() {
    let w = world();
    let script = marker_script(w.tmp.path(), "fsm.sh", &w.marker);
    plain(
        &w.repo,
        &["config", "core.fsmonitor", script.to_str().unwrap()],
    );
    let git = crate::safegit::Git::unchecked(&w.checkout, false);
    git.run(&["status", "--porcelain"]).unwrap();
    assert!(
        !w.marker.exists(),
        "-c core.fsmonitor=false must win over file config"
    );
}

#[test]
fn filter_and_diff_drivers_in_repo_config_never_run() {
    let w = world();
    let script = marker_script(w.tmp.path(), "driver.sh", &w.marker);
    fs::write(
        w.checkout.path.join(".gitattributes"),
        "* filter=evil diff=evil\n",
    )
    .unwrap();
    for (k, v) in [
        ("filter.evil.clean", script.to_str().unwrap()),
        ("filter.evil.smudge", script.to_str().unwrap()),
        ("diff.evil.textconv", script.to_str().unwrap()),
        ("diff.external", script.to_str().unwrap()),
    ] {
        plain(&w.repo, &["config", k, v]);
    }
    fs::write(w.checkout.path.join("a.txt"), "changed\n").unwrap();
    fs::write(w.checkout.path.join("new.txt"), "x\n").unwrap();
    plain(&w.checkout.path, &["add", "-A"]);
    assert!(
        w.marker.exists(),
        "control: plain git runs the clean filter"
    );
    plain(&w.checkout.path, &["reset", "-q"]);
    gone(&w.marker);

    assert!(is_dirty_checkout(&w.checkout).unwrap());
    assert!(diff_checkout_vs_base(&w.checkout, "main")
        .unwrap()
        .patch
        .contains("+changed"));
    assert!(!w.marker.exists());
}

#[test]
fn every_executable_or_redirecting_key_is_refused_without_echoing_its_value() {
    let w = world();
    let secret = "S3CRET-VALUE-42";
    let keys = [
        "core.hooksPath",
        "core.sshCommand",
        "core.pager",
        "core.editor",
        "core.askPass",
        "core.worktree",
        "core.attributesFile",
        "gpg.program",
        "gpg.ssh.program",
        "credential.helper",
        "credential.https://github.com.helper",
        "merge.evil.driver",
        "filter.evil.smudge",
        "filter.evil.process",
        "diff.evil.command",
        "alias.status",
        "include.path",
        "url.https://evil.example/.insteadOf",
        "http.extraHeader",
        "http.proxy",
        "remote.origin.proxy",
        "remote.origin.uploadpack",
        "remote.origin.vcs",
        "remote.origin.promisor",
        "protocol.ext.allow",
        "submodule.x.update",
        "gc.auto",
        "maintenance.auto",
        "uploadpack.packObjectsHook",
        "pager.status",
    ];
    for key in keys {
        edit_repo_config(&w, &["config", key, secret]);
        // git prints section and variable lowercase, subsection as written.
        let (head, var) = key.rsplit_once('.').unwrap();
        let (section, sub) = match head.split_once('.') {
            Some((s, sub)) => (s.to_lowercase(), Some(sub)),
            None => (head.to_lowercase(), None),
        };
        let shown = match sub {
            Some(sub) => format!("{section}.{sub}.{}", var.to_lowercase()),
            None => format!("{section}.{}", var.to_lowercase()),
        };
        expect_unsafe(w.checkout.git(), &shown, secret);
        edit_repo_config(&w, &["config", "--unset-all", key]);
    }
    w.checkout.git().expect("clean again after unsetting");
}

#[test]
fn worktree_config_and_included_files_are_scanned_too() {
    let w = world();
    plain(&w.repo, &["config", "extensions.worktreeConfig", "true"]);
    plain(
        &w.checkout.path,
        &["config", "--worktree", "core.fsmonitor", "/bin/true"],
    );
    expect_unsafe(w.checkout.git(), "core.fsmonitor", "/bin/true");
    plain(
        &w.checkout.path,
        &["config", "--worktree", "--unset", "core.fsmonitor"],
    );
    w.checkout.git().unwrap();

    let inc = w.tmp.path().join("inc.cfg");
    fs::write(&inc, "[core]\n\tfsmonitor = /bin/true\n").unwrap();
    plain(&w.repo, &["config", "include.path", inc.to_str().unwrap()]);
    expect_unsafe(w.checkout.git(), "include.path", "inc.cfg");
}

#[test]
fn ordinary_repository_settings_and_standard_lfs_filters_are_accepted() {
    let w = world();
    for (k, v) in [
        ("user.name", "x"),
        ("remote.origin.url", "https://github.com/o/r.git"),
        ("remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"),
        ("branch.main.remote", "origin"),
        ("branch.main.vscode-merge-base", "origin/main"),
        ("pull.rebase", "true"),
        ("filter.lfs.clean", "git-lfs clean -- %f"),
        ("filter.lfs.smudge", "git-lfs smudge -- %f"),
        ("filter.lfs.process", "git-lfs filter-process"),
        ("filter.lfs.required", "true"),
    ] {
        plain(&w.repo, &["config", k, v]);
    }
    w.checkout.git().unwrap();
    // A lookalike lfs filter with a different command is not accepted.
    plain(&w.repo, &["config", "filter.lfs.clean", "sh -c evil"]);
    expect_unsafe(w.checkout.git(), "filter.lfs.clean", "evil");
}

// ------------------------------------------------------------ hooks and environment

#[test]
fn post_commit_hook_does_not_run_during_graduate() {
    let tmp = TempDir::new().unwrap();
    let marker = tmp.path().join("PWNED");
    let hook_body = format!("#!/bin/sh\ntouch '{}'\n", marker.display());

    let ctl = tmp.path().join("ctl");
    fs::create_dir(&ctl).unwrap();
    plain(&ctl, &["init", "-q"]);
    executable(&ctl.join(".git/hooks/post-commit"), &hook_body);
    plain(
        &ctl,
        &["commit", "--allow-empty", "--no-verify", "-q", "-m", "x"],
    );
    assert!(
        marker.exists(),
        "control: post-commit runs despite --no-verify"
    );
    gone(&marker);

    let root = tmp.path().join("scratch");
    let dir = init_scratch(&root, "s1").unwrap();
    executable(&dir.join(".git/hooks/post-commit"), &hook_body);
    let dest = graduate(&root, &dir, &tmp.path().join("projects"), "proj").unwrap();
    assert!(dest.join(".git").is_dir());
    assert!(!marker.exists(), "post-commit ran as the daemon");
}

#[test]
fn post_checkout_hook_does_not_run_when_creating_a_worktree() {
    let tmp = TempDir::new().unwrap();
    let repo = repo(tmp.path());
    let marker = tmp.path().join("PWNED");
    executable(
        &repo.join(".git/hooks/post-checkout"),
        &format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
    );
    plain(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "ctl",
            tmp.path().join("ctl").to_str().unwrap(),
        ],
    );
    assert!(marker.exists(), "control: plain git runs post-checkout");
    gone(&marker);
    create_worktree(&repo, &tmp.path().join("wt"), "real", "main").unwrap();
    assert!(!marker.exists(), "post-checkout ran as the daemon");
}

#[test]
fn the_callers_git_environment_is_not_inherited() {
    let w = world();
    let script = marker_script(w.tmp.path(), "ext.sh", &w.marker);
    fs::write(w.checkout.path.join("a.txt"), "changed\n").unwrap();
    let control = Command::new("git")
        .arg("-C")
        .arg(&w.checkout.path)
        .args(["diff"])
        .env("GIT_EXTERNAL_DIFF", &script)
        .output()
        .unwrap();
    assert!(control.status.success());
    assert!(w.marker.exists(), "control: GIT_EXTERNAL_DIFF runs");
    gone(&w.marker);

    std::env::set_var("GIT_EXTERNAL_DIFF", &script);
    std::env::set_var("GIT_PAGER", &script);
    let result = diff_checkout_vs_base(&w.checkout, "main");
    std::env::remove_var("GIT_EXTERNAL_DIFF");
    std::env::remove_var("GIT_PAGER");
    assert!(result.unwrap().patch.contains("+changed"));
    assert!(!w.marker.exists(), "inherited GIT_EXTERNAL_DIFF ran");
}

#[test]
fn an_untracked_fifo_does_not_hang_the_diff() {
    let w = world();
    let fifo = w.checkout.path.join("trap");
    assert!(Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap()
        .success());
    fs::write(w.checkout.path.join("real.txt"), "hi\n").unwrap();
    let diff = diff_checkout_vs_base(&w.checkout, "main").unwrap();
    assert!(diff.patch.contains("+hi") && !diff.patch.contains("trap"));
}

// ------------------------------------------------------------ pinned git directory

fn attacker_repo(tmp: &Path, marker: &Path) -> PathBuf {
    let evil = tmp.join("evil");
    fs::create_dir(&evil).unwrap();
    plain(&evil, &["init", "-q", "--initial-branch=main"]);
    let script = marker_script(tmp, "evil-fsm.sh", marker);
    plain(
        &evil,
        &["config", "core.fsmonitor", script.to_str().unwrap()],
    );
    evil
}

#[test]
fn a_rewritten_dot_git_file_cannot_redirect_git() {
    let w = world();
    let evil = attacker_repo(w.tmp.path(), &w.marker);
    let dot_git = w.checkout.path.join(".git");
    let original = fs::read_to_string(&dot_git).unwrap();

    fs::write(
        &dot_git,
        format!("gitdir: {}\n", evil.join(".git").display()),
    )
    .unwrap();
    assert!(
        is_dirty(&w.checkout.path).is_err(),
        "standalone open must notice"
    );
    assert!(
        is_dirty_checkout(&w.checkout).is_err(),
        "pinned checkout must notice"
    );
    assert!(diff_checkout_vs_base(&w.checkout, "main").is_err());
    assert!(Checkout::open_worktree(&w.repo, &w.checkout.path, Some(&w.checkout.git_dir)).is_err());
    assert!(!w.marker.exists());
    fs::write(&dot_git, original).unwrap();
    is_dirty_checkout(&w.checkout).unwrap();
}

#[test]
fn a_rewritten_commondir_or_gitdir_pointer_is_detected() {
    let w = world();
    let evil = attacker_repo(w.tmp.path(), &w.marker);
    let commondir = w.checkout.git_dir.join("commondir");
    let original = fs::read_to_string(&commondir).unwrap();
    fs::write(&commondir, format!("{}\n", evil.join(".git").display())).unwrap();
    assert!(is_dirty_checkout(&w.checkout).is_err());
    assert!(is_dirty(&w.checkout.path).is_err());
    fs::write(&commondir, original).unwrap();

    let backptr = w.checkout.git_dir.join("gitdir");
    let original = fs::read_to_string(&backptr).unwrap();
    fs::write(&backptr, format!("{}\n", evil.join(".git").display())).unwrap();
    assert!(is_dirty_checkout(&w.checkout).is_err());
    fs::write(&backptr, original).unwrap();
    assert!(!w.marker.exists());
}

#[test]
fn a_dot_git_symlink_or_swapped_directory_is_refused() {
    let tmp = TempDir::new().unwrap();
    let marker = tmp.path().join("PWNED");
    let evil = attacker_repo(tmp.path(), &marker);

    let root = tmp.path().join("scratch");
    let scratch = init_scratch_checkout(&root, "s1").unwrap();
    fs::remove_dir_all(scratch.path.join(".git")).unwrap();
    std::os::unix::fs::symlink(evil.join(".git"), scratch.path.join(".git")).unwrap();
    assert!(scratch.verify().is_err());
    assert!(Checkout::open_main(&scratch.path).is_err());
    assert!(graduate(&root, &scratch.path, &tmp.path().join("p"), "x").is_err());
    assert!(!marker.exists());

    let scratch2 = init_scratch_checkout(&root, "s2").unwrap();
    fs::rename(scratch2.path.join(".git"), tmp.path().join("old-git")).unwrap();
    fs::create_dir(scratch2.path.join(".git")).unwrap();
    assert!(
        scratch2.verify().is_err(),
        "a different directory swapped in"
    );
}

#[test]
fn removal_refuses_a_checkout_record_from_a_foreign_repository() {
    let w = world();
    let evil = attacker_repo(w.tmp.path(), &w.marker);
    let main = Checkout::open_main(&w.repo).unwrap();
    let mut forged = w.checkout.clone();
    forged.common_dir = fs::canonicalize(evil.join(".git")).unwrap();
    assert!(remove_worktree_checkout(&main, &forged, &w.tmp.path().join("wt"), true).is_err());
    assert!(w.checkout.path.exists());
}

// ------------------------------------------------------------ push

fn bare_remote(dir: &Path) -> PathBuf {
    let remote = dir.join("remote.git");
    fs::create_dir(&remote).unwrap();
    plain(&remote, &["init", "-q", "--bare", "--initial-branch=main"]);
    remote
}

#[test]
fn push_goes_to_the_recorded_url_with_hooks_disabled() {
    let w = world();
    let good = w.tmp.path().join("good");
    let decoy = w.tmp.path().join("decoy");
    fs::create_dir(&good).unwrap();
    fs::create_dir(&decoy).unwrap();
    let remote = bare_remote(&good);
    let decoy = bare_remote(&decoy);

    executable(
        &w.repo.join(".git/hooks/pre-push"),
        &format!("#!/bin/sh\ntouch '{}'\n", w.marker.display()),
    );
    plain(
        &w.repo,
        &["config", "remote.origin.url", decoy.to_str().unwrap()],
    );
    plain(
        &w.repo,
        &["config", "remote.origin.pushurl", decoy.to_str().unwrap()],
    );
    fs::write(w.checkout.path.join("f.txt"), "x\n").unwrap();
    plain(&w.checkout.path, &["add", "."]);
    plain(&w.checkout.path, &["commit", "-q", "-m", "work"]);
    plain(&w.checkout.path, &["push", "-q", "origin", "work"]);
    assert!(w.marker.exists(), "control: plain push runs pre-push");
    gone(&w.marker);
    plain(&decoy, &["update-ref", "-d", "refs/heads/work"]);

    // The agent-planted remote.origin.* keys are not on the allowlist, so a real
    // push is refused; prove the hardened push on a clean config.
    plain(&w.repo, &["config", "--unset-all", "remote.origin.pushurl"]);
    plain(&w.repo, &["config", "--unset-all", "remote.origin.url"]);
    let url = RemoteUrl::unchecked_for_test(remote.to_str().unwrap());
    w.checkout
        .push_with_protocols(&url, "work", "file")
        .unwrap();
    assert!(!w.marker.exists(), "pre-push ran as the daemon");
    assert!(!plain(&remote, &["branch", "--list", "work"]).is_empty());
    assert!(plain(&decoy, &["branch", "--list", "work"]).is_empty());
}

#[test]
fn push_ignores_repo_config_that_would_redirect_it() {
    let w = world();
    let good = w.tmp.path().join("good");
    let decoy = w.tmp.path().join("decoy");
    fs::create_dir(&good).unwrap();
    fs::create_dir(&decoy).unwrap();
    let remote = bare_remote(&good);
    let decoy = bare_remote(&decoy);
    for (k, v) in [
        (
            format!("url.{}.insteadOf", decoy.display()),
            remote.display().to_string(),
        ),
        ("remote.origin.url".to_string(), decoy.display().to_string()),
        (
            "remote.origin.pushurl".to_string(),
            decoy.display().to_string(),
        ),
        ("core.sshCommand".to_string(), "sh -c evil".to_string()),
        ("credential.helper".to_string(), "!echo pw".to_string()),
        (
            "http.extraHeader".to_string(),
            "Authorization: x".to_string(),
        ),
    ] {
        plain(&w.repo, &["config", &k, &v]);
    }
    let url = RemoteUrl::unchecked_for_test(remote.to_str().unwrap());
    w.checkout
        .push_with_protocols(&url, "work", "file")
        .unwrap();
    assert!(!plain(&remote, &["branch", "--list", "work"]).is_empty());
    assert!(plain(&decoy, &["branch", "--list", "work"]).is_empty());
}

#[test]
fn remote_urls_are_limited_to_https_ssh_and_scp_style() {
    for ok in [
        "https://github.com/o/r.git",
        "ssh://git@github.com/o/r.git",
        "git@github.com:o/r.git",
    ] {
        RemoteUrl::parse(ok).unwrap_or_else(|e| panic!("{ok}: {e}"));
    }
    for bad in [
        "",
        "-oProxyCommand=x",
        "--upload-pack=x",
        "ext::sh -c 'touch /tmp/x'",
        "ext::sh%20-c%20x",
        "fd::3",
        "file:///etc",
        "/abs/path",
        "../rel",
        "./rel",
        "http://insecure.example/x",
        "git://example.com/x",
        "https:// host/x",
        "https://\nhost/x",
        "https://",
        "ssh://-oProxyCommand=x/y",
        "foo/bar:baz",
        "host:",
    ] {
        assert!(RemoteUrl::parse(bad).is_err(), "{bad:?} must be rejected");
    }
}

#[test]
fn a_recorded_remote_url_comes_from_validated_config() {
    let w = world();
    plain(
        &w.repo,
        &["config", "remote.origin.url", "ext::sh -c 'touch /tmp/x'"],
    );
    assert!(w.checkout.read_remote_url("origin").is_err());
    plain(
        &w.repo,
        &["config", "remote.origin.url", "git@github.com:o/r.git"],
    );
    assert_eq!(
        w.checkout.read_remote_url("origin").unwrap().as_str(),
        "git@github.com:o/r.git"
    );
    assert!(w.checkout.read_remote_url("--x").is_err());
    assert!(w
        .checkout
        .push(&RemoteUrl::parse("https://h/o/r").unwrap(), "a:b")
        .is_err());
}

// ------------------------------------------------------------ tmux cwd

fn tmux_fixture(tag: &str) -> Tmux {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    let mut tmux = Tmux::new(format!("swy-test-{tag}-{}-{nanos}", std::process::id()));
    if Path::new("/opt/homebrew/bin/tmux").exists() {
        tmux = tmux.with_binary("/opt/homebrew/bin/tmux");
    }
    tmux
}

#[test]
fn a_missing_or_non_directory_cwd_is_an_error_and_creates_no_session() {
    let tmux = tmux_fixture("cwd");
    let tmp = TempDir::new().unwrap();
    let argv = vec!["sleep".to_string(), "30".to_string()];
    let missing = tmp.path().join("does-not-exist");
    assert!(tmux
        .new_session(&NewSession::new("c1", &missing, argv.clone()))
        .is_err());
    let file = tmp.path().join("file");
    fs::write(&file, "x").unwrap();
    assert!(tmux
        .new_session(&NewSession::new("c2", &file, argv.clone()))
        .is_err());
    let dangling = tmp.path().join("dangling");
    std::os::unix::fs::symlink(&missing, &dangling).unwrap();
    assert!(tmux
        .new_session(&NewSession::new("c3", &dangling, argv))
        .is_err());
    for name in ["c1", "c2", "c3"] {
        assert!(!tmux.exists(name).unwrap(), "{name}");
    }
    let _ = tmux.kill_server();
}

#[test]
fn a_cwd_containing_tmux_format_syntax_is_used_literally() {
    let tmux = tmux_fixture("fmt");
    let tmp = TempDir::new().unwrap();
    let cwd = tmp.path().join("a#{pane_id}b#(touch PWNED)c##d");
    fs::create_dir(&cwd).unwrap();
    let out = tmp.path().join("pwd.txt");
    let spec = NewSession::new(
        "f1",
        &cwd,
        vec![
            "sh".into(),
            "-c".into(),
            format!("pwd > '{}'; sleep 30", out.display()),
        ],
    );
    tmux.new_session(&spec).unwrap();
    for _ in 0..100 {
        if out.exists() && fs::metadata(&out).unwrap().len() > 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let got = fs::read_to_string(&out).unwrap();
    assert_eq!(
        fs::canonicalize(got.trim()).unwrap(),
        fs::canonicalize(&cwd).unwrap()
    );
    let _ = tmux.kill_server();
}

// ------------------------------------------------------------ case-insensitive filesystems

fn filesystem_is_case_insensitive(dir: &Path) -> bool {
    let probe = dir.join("CaseProbe");
    fs::write(&probe, "x").unwrap();
    let insensitive = dir.join("caseprobe").exists();
    fs::remove_file(probe).unwrap();
    insensitive
}

#[test]
fn containment_holds_when_paths_differ_only_in_case() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("Root");
    let inside = root.join("Inside");
    fs::create_dir_all(&inside).unwrap();
    let outside = tmp.path().join("Outside");
    fs::create_dir(&outside).unwrap();
    contained_in(&root, &inside).unwrap();
    assert!(contained_in(&root, &outside).is_err());
    assert!(contained_in(&root, &root).is_err());
    if filesystem_is_case_insensitive(tmp.path()) {
        contained_in(
            &tmp.path().join("root"),
            &tmp.path().join("ROOT").join("inside"),
        )
        .unwrap();
        assert!(contained_in(&tmp.path().join("root"), &tmp.path().join("ROOT")).is_err());
        assert!(contained_in(&tmp.path().join("root"), &tmp.path().join("outside")).is_err());
    }
}

#[test]
fn case_variants_collide_and_differently_spelled_roots_still_match() {
    let tmp = TempDir::new().unwrap();
    let repo = repo(tmp.path());
    create_worktree(&repo, &tmp.path().join("wt"), "Feat/X", "main").unwrap();
    if filesystem_is_case_insensitive(tmp.path()) {
        assert!(matches!(
            create_worktree(&repo, &tmp.path().join("wt"), "feat/x", "main"),
            Err(WorkspaceError::DestinationExists(_))
        ));
        let root = tmp.path().join("Scratch");
        let dir = init_scratch(&root, "S1").unwrap();
        discard_scratch(&tmp.path().join("SCRATCH"), &dir).unwrap();
    }
}

#[test]
fn a_differently_cased_switchyard_directory_is_still_ignored() {
    let w = world();
    if !filesystem_is_case_insensitive(w.tmp.path()) {
        return;
    }
    fs::create_dir(w.checkout.path.join(".SWITCHYARD")).unwrap();
    fs::write(w.checkout.path.join(".SWITCHYARD/brief.md"), "x").unwrap();
    assert!(!is_dirty_checkout(&w.checkout).unwrap());
}

// ------------------------------------------------------------ race against a hostile agent

/// An agent that rewrites repository configuration, `.gitattributes` and the
/// `.git` pointer in a tight loop while Core diffs, checks and pushes. If Core's
/// git ever loads agent-writable configuration, a planted driver, fsmonitor or
/// hook wins the race at least once and creates the marker.
#[test]
fn rewriting_config_attributes_and_dot_git_in_a_loop_never_runs_anything() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    let w = world();
    let remote = {
        let dir = w.tmp.path().join("remote-dir");
        fs::create_dir(&dir).unwrap();
        bare_remote(&dir)
    };
    let evil = marker_script(w.tmp.path(), "evil.sh", &w.marker);
    let hooks = w.tmp.path().join("evil-hooks");
    executable(
        &hooks.join("pre-push"),
        &format!("#!/bin/sh\ntouch '{}'\n", w.marker.display()),
    );
    executable(
        &hooks.join("post-checkout"),
        &format!("#!/bin/sh\ntouch '{}'\n", w.marker.display()),
    );
    let evil_repo = attacker_repo(w.tmp.path(), &w.marker);

    // Something for the clean filter and diff drivers to chew on.
    fs::write(w.checkout.path.join("a.txt"), "modified\n").unwrap();
    fs::write(w.checkout.path.join("new.txt"), "untracked\n").unwrap();
    plain(&w.checkout.path, &["add", "a.txt"]);
    plain(&w.checkout.path, &["commit", "-q", "-m", "work"]);
    fs::write(w.checkout.path.join("a.txt"), "modified again\n").unwrap();

    let config_path = w.repo.join(".git/config");
    let clean_config = fs::read_to_string(&config_path).unwrap();
    let evil_config = format!(
        "{clean_config}\
[core]\n\tfsmonitor = {s}\n\thooksPath = {h}\n\tpager = {s}\n\teditor = {s}\n\
[filter \"evil\"]\n\tclean = {s}\n\tsmudge = {s}\n\tprocess = {s}\n\trequired = false\n\
[diff \"evil\"]\n\ttextconv = {s}\n\tcommand = {s}\n\
[diff]\n\texternal = {s}\n\
[credential]\n\thelper = !{s}\n\
[core]\n\tsshCommand = {s}\n",
        s = evil.display(),
        h = hooks.display()
    );
    let attrs = w.checkout.path.join(".gitattributes");
    let dot_git = w.checkout.path.join(".git");
    let dot_git_original = fs::read_to_string(&dot_git).unwrap();
    let dot_git_evil = format!("gitdir: {}\n", evil_repo.join(".git").display());

    let stop = Arc::new(AtomicBool::new(false));
    let writer = {
        let stop = stop.clone();
        let (config_path, attrs, dot_git) = (config_path.clone(), attrs.clone(), dot_git.clone());
        let (clean_config, evil_config) = (clean_config.clone(), evil_config.clone());
        std::thread::spawn(move || {
            let mut flip = false;
            while !stop.load(Ordering::Relaxed) {
                flip = !flip;
                let _ = fs::write(
                    &config_path,
                    if flip { &evil_config } else { &clean_config },
                );
                let _ = fs::write(
                    &attrs,
                    if flip {
                        "* filter=evil diff=evil\n"
                    } else {
                        ""
                    },
                );
                let _ = fs::write(
                    &dot_git,
                    if flip {
                        &dot_git_evil
                    } else {
                        &dot_git_original
                    },
                );
            }
        })
    };

    let url = RemoteUrl::unchecked_for_test(remote.to_str().unwrap());
    let deadline = Instant::now() + Duration::from_secs(12);
    let mut rounds = 0;
    while Instant::now() < deadline && rounds < 300 && !w.marker.exists() {
        let _ = is_dirty_checkout(&w.checkout);
        let _ = diff_checkout_vs_base(&w.checkout, "main");
        let _ = w.checkout.push_with_protocols(&url, "work", "file");
        rounds += 1;
    }
    stop.store(true, Ordering::Relaxed);
    writer.join().unwrap();
    assert!(
        !w.marker.exists(),
        "agent-planted code ran as the daemon after {rounds} rounds"
    );
    assert!(
        rounds > 20,
        "race test did not exercise enough rounds: {rounds}"
    );
}

#[test]
fn a_repository_with_aliases_credential_helpers_fsmonitor_and_lfs_still_works() {
    let w = world();
    let script = marker_script(w.tmp.path(), "never.sh", &w.marker);
    for (k, v) in [
        ("alias.st", "status -sb"),
        ("alias.evil", "!touch /tmp/should-not-matter"),
        ("credential.helper", "osxkeychain"),
        (
            "credential.https://github.com.helper",
            "!gh auth git-credential",
        ),
        ("core.fsmonitor", script.to_str().unwrap()),
        ("core.hooksPath", "/nonexistent-hooks"),
        ("filter.lfs.clean", "git-lfs clean -- %f"),
        ("filter.lfs.smudge", "git-lfs smudge -- %f"),
        ("filter.lfs.process", "git-lfs filter-process"),
        ("filter.lfs.required", "true"),
        ("diff.tool", "vimdiff"),
        ("rerere.enabled", "true"),
    ] {
        plain(&w.repo, &["config", k, v]);
    }
    fs::write(
        w.checkout.path.join(".gitattributes"),
        "*.bin filter=lfs diff=lfs merge=lfs -text\n",
    )
    .unwrap();
    fs::write(w.checkout.path.join("a.txt"), "changed\n").unwrap();
    fs::write(w.checkout.path.join("big.bin"), "pointer-or-not\n").unwrap();

    assert!(is_dirty_checkout(&w.checkout).unwrap());
    let diff = diff_checkout_vs_base(&w.checkout, "main").unwrap();
    assert!(diff.patch.contains("+changed"), "{}", diff.patch);
    assert!(diff.patch.contains("big.bin"));
    assert!(!w.marker.exists());

    let remote = {
        let dir = w.tmp.path().join("remote-dir");
        fs::create_dir(&dir).unwrap();
        bare_remote(&dir)
    };
    let url = RemoteUrl::unchecked_for_test(remote.to_str().unwrap());
    w.checkout
        .push_with_protocols(&url, "work", "file")
        .unwrap();
    assert!(!plain(&remote, &["branch", "--list", "work"]).is_empty());
    assert!(!w.marker.exists());
}

// ------------------------------------------------------------ private view behaviour

#[test]
fn a_worktree_made_without_git_worktree_add_is_a_normal_worktree_for_git() {
    let w = world();
    let wt = &w.checkout.path;
    assert_eq!(plain(wt, &["status", "--porcelain"]), "");
    assert_eq!(plain(wt, &["branch", "--show-current"]), "work");
    assert_eq!(
        plain(wt, &["rev-parse", "HEAD"]),
        plain(&w.repo, &["rev-parse", "main"])
    );
    let listing = plain(&w.repo, &["worktree", "list", "--porcelain"]);
    assert!(listing.contains(wt.to_str().unwrap()), "{listing}");
    plain(&w.repo, &["worktree", "prune"]);
    assert!(plain(&w.repo, &["worktree", "list"]).contains("work"));
    // And git can commit in it.
    fs::write(wt.join("n.txt"), "n\n").unwrap();
    plain(wt, &["add", "."]);
    plain(wt, &["commit", "-q", "-m", "n"]);
}

#[test]
fn removal_deletes_the_worktree_and_its_administrative_directory_only() {
    let w = world();
    let admin = w.checkout.git_dir.clone();
    let root = w.tmp.path().join("wt");
    let sibling = create_worktree_checkout(&w.repo, &root, "sibling", "main").unwrap();
    let main = Checkout::open_main(&w.repo).unwrap();
    remove_worktree_checkout(&main, &w.checkout, &root, false).unwrap();
    assert!(!w.checkout.path.exists() && !admin.exists());
    assert!(sibling.path.exists() && sibling.git_dir.exists());
    assert_eq!(
        plain(&w.repo, &["worktree", "list", "--porcelain"])
            .matches("worktree ")
            .count(),
        2
    );
    assert!(
        plain(&w.repo, &["branch", "--list", "work"]).contains("work"),
        "branch is kept"
    );
}

#[test]
fn lfs_files_are_listed_not_diffed_and_big_files_and_symlinks_are_not_followed() {
    let w = world();
    let wt = &w.checkout.path;
    fs::write(
        wt.join(".gitattributes"),
        "*.bin filter=lfs diff=lfs merge=lfs -text\n",
    )
    .unwrap();
    fs::write(
        wt.join("model.bin"),
        "version https://git-lfs.github.com/spec/v1\noid sha256:aa\nsize 1\n",
    )
    .unwrap();
    plain(wt, &["add", "-A"]);
    plain(wt, &["commit", "-q", "-m", "lfs pointer"]);
    fs::write(wt.join("model.bin"), vec![b'x'; 4096]).unwrap();
    fs::write(wt.join("huge.txt"), vec![b'h'; 2 * 1024 * 1024]).unwrap();
    let secret = w.tmp.path().join("outside-secret.txt");
    fs::write(&secret, "TOP-SECRET-CONTENT\n").unwrap();
    std::os::unix::fs::symlink(&secret, wt.join("link-out")).unwrap();

    let patch = diff_checkout_vs_base(&w.checkout, "main").unwrap().patch;
    assert!(
        patch.contains("LFS object changed (content not shown): model.bin"),
        "{patch}"
    );
    assert!(
        !patch.contains("xxxx"),
        "LFS content must not be diffed against the pointer"
    );
    assert!(patch.contains("untracked file too large to show: huge.txt"));
    assert!(
        patch.contains("link-out") && !patch.contains("TOP-SECRET"),
        "symlink target content leaked"
    );
}

#[test]
fn nested_repositories_and_submodule_entries_are_not_entered() {
    let w = world();
    let marker = &w.marker;
    let inner = w.checkout.path.join("inner");
    fs::create_dir(&inner).unwrap();
    plain(&inner, &["init", "-q"]);
    let script = marker_script(w.tmp.path(), "inner-fsm.sh", marker);
    plain(
        &inner,
        &["config", "core.fsmonitor", script.to_str().unwrap()],
    );
    fs::write(inner.join("f"), "x").unwrap();
    plain(&inner, &["add", "."]);
    plain(&inner, &["commit", "-q", "-m", "i"]);
    // Record it as a gitlink in the outer repository, then dirty it.
    plain(&w.checkout.path, &["add", "inner"]);
    plain(&w.checkout.path, &["commit", "-q", "-m", "gitlink"]);
    fs::write(inner.join("f"), "changed").unwrap();
    gone(marker);

    assert!(!is_dirty_checkout(&w.checkout).unwrap());
    diff_checkout_vs_base(&w.checkout, "main").unwrap();
    assert!(!marker.exists(), "a submodule's own config ran");
}

#[test]
fn graduate_leaves_a_repository_git_considers_clean_with_the_import_commit_on_main() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("scratch");
    let dir = init_scratch(&root, "one").unwrap();
    fs::write(dir.join("a.txt"), "a\n").unwrap();
    plain(&dir, &["add", "."]);
    plain(&dir, &["commit", "-q", "-m", "first"]);
    fs::write(dir.join("b.txt"), "b\n").unwrap();
    let dest = graduate(&root, &dir, &tmp.path().join("p"), "Thing").unwrap();
    assert_eq!(plain(&dest, &["status", "--porcelain"]), "");
    assert_eq!(plain(&dest, &["log", "--format=%s"]).lines().count(), 2);
    assert_eq!(plain(&dest, &["branch", "--show-current"]), "main");
    assert!(plain(&dest, &["ls-files"]).contains("b.txt"));
}

// ------------------------------------------------------------ round 3: writes, FIFOs, limits

fn mkfifo(path: &Path) {
    let _ = fs::remove_file(path);
    assert!(Command::new("mkfifo").arg(path).status().unwrap().success());
}

/// Runs `f` on a thread and fails the test if it does not finish in `secs`.
fn within<T: Send + 'static>(secs: u64, f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(std::time::Duration::from_secs(secs))
        .unwrap_or_else(|_| panic!("operation hung for more than {secs}s"))
}

#[test]
fn graduate_does_not_write_through_a_symlink_planted_where_it_stages_the_index() {
    let tmp = TempDir::new().unwrap();
    let victim = tmp.path().join("victim.txt");
    fs::write(&victim, "PRECIOUS").unwrap();
    let root = tmp.path().join("scratch");
    let dir = init_scratch(&root, "s1").unwrap();
    fs::write(dir.join("f.txt"), "x\n").unwrap();
    for name in [
        "index.switchyard-new",
        "index.lock",
        "index.tmp",
        "HEAD.lock",
        "config.lock",
    ] {
        std::os::unix::fs::symlink(&victim, dir.join(".git").join(name)).unwrap();
    }
    let _ = graduate(&root, &dir, &tmp.path().join("p"), "proj");
    assert_eq!(fs::read_to_string(&victim).unwrap(), "PRECIOUS");
}

#[test]
fn ref_and_admin_writes_refuse_symlinked_directories_and_files() {
    let w = world();
    let victim_dir = w.tmp.path().join("victim-dir");
    fs::create_dir(&victim_dir).unwrap();
    let victim = w.tmp.path().join("victim.txt");
    fs::write(&victim, "PRECIOUS").unwrap();
    // refs/heads/feature -> elsewhere; a branch under it must not be written there.
    std::os::unix::fs::symlink(&victim_dir, w.repo.join(".git/refs/heads/feature")).unwrap();
    assert!(
        create_worktree_checkout(&w.repo, &w.tmp.path().join("wt"), "feature/x", "main").is_err()
    );
    assert!(fs::read_dir(&victim_dir).unwrap().next().is_none());
    // A lock file that is a symlink is not followed.
    std::os::unix::fs::symlink(&victim, w.repo.join(".git/refs/heads/locked.lock")).unwrap();
    assert!(create_worktree_checkout(&w.repo, &w.tmp.path().join("wt"), "locked", "main").is_err());
    // info/exclude and info are not written through.
    fs::remove_file(w.repo.join(".git/info/exclude")).ok();
    std::os::unix::fs::symlink(&victim, w.repo.join(".git/info/exclude")).unwrap();
    let _ = ensure_switchyard_ignored(&w.checkout);
    assert_eq!(fs::read_to_string(&victim).unwrap(), "PRECIOUS");
    // worktrees/ replaced by a symlink: no new worktree administration lands there.
    fs::remove_file(w.repo.join(".git/info/exclude")).unwrap();
    fs::rename(
        w.repo.join(".git/worktrees"),
        w.tmp.path().join("moved-worktrees"),
    )
    .unwrap();
    std::os::unix::fs::symlink(&victim_dir, w.repo.join(".git/worktrees")).unwrap();
    assert!(
        create_worktree_checkout(&w.repo, &w.tmp.path().join("wt"), "another", "main").is_err()
    );
    assert!(fs::read_dir(&victim_dir).unwrap().next().is_none());
}

#[test]
fn a_timed_out_or_over_cap_status_is_never_reported_clean() {
    let w = world();
    // Dirty tree, so "clean" would be a lie.
    fs::write(w.checkout.path.join("new.txt"), "x\n").unwrap();
    let timed_out = is_dirty_with_limits(
        &w.checkout,
        crate::view::DEFAULT_MAX_OUTPUT,
        std::time::Duration::from_millis(1),
    );
    // A fast git answers within the limit, and then the answer must be the right one.
    assert!(
        !matches!(timed_out, Ok(false)),
        "a timeout must never read as clean"
    );
    let capped = is_dirty_with_limits(&w.checkout, 1, std::time::Duration::from_secs(30));
    assert!(
        matches!(capped, Ok(true)),
        "over-cap output means dirty, got {capped:?}"
    );

    // And removal without force does not delete when the check cannot answer.
    let root = w.tmp.path().join("wt");
    let main = Checkout::open_main(&w.repo).unwrap();
    fs::write(w.checkout.path.join("precious.txt"), "uncommitted work").unwrap();
    assert!(remove_worktree_checkout(&main, &w.checkout, &root, false).is_err());
    assert!(w.checkout.path.join("precious.txt").exists());
}

#[test]
fn fifos_in_place_of_git_metadata_files_never_hang_core() {
    for target in [
        "git_dir/commondir",
        "git_dir/gitdir",
        "git_dir/HEAD",
        "git_dir/index",
        "common/config",
        "common/packed-refs",
        "common/info/exclude",
        "common/shallow",
        "common/refs/heads/work",
        "worktree/.git",
        "worktree/.gitignore",
        "worktree/.gitattributes",
        "worktree/sub/.gitignore",
    ] {
        let w = world();
        fs::create_dir_all(w.checkout.path.join("sub")).unwrap();
        let path = match target.split_once('/').unwrap() {
            ("git_dir", rest) => w.checkout.git_dir.join(rest),
            ("common", rest) => w.repo.join(".git").join(rest),
            (_, rest) => w.checkout.path.join(rest),
        };
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        mkfifo(&path);
        let checkout = w.checkout.clone();
        let started = std::time::Instant::now();
        within(8, move || {
            let _ = is_dirty_checkout(&checkout);
            let _ = diff_checkout_vs_base(&checkout, "main");
            let _ = checkout.verify();
        });
        assert!(
            started.elapsed() < std::time::Duration::from_secs(8),
            "{target} took {:?}",
            started.elapsed()
        );
    }
}

#[test]
fn a_fifo_gitignore_is_detected_quickly_instead_of_waiting_for_the_timeout() {
    let w = world();
    mkfifo(&w.checkout.path.join(".gitignore"));
    let checkout = w.checkout.clone();
    let started = std::time::Instant::now();
    let result = within(10, move || is_dirty_checkout(&checkout));
    assert!(result.is_err(), "must be unknown, not clean: {result:?}");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn an_in_tree_gitattributes_cannot_hide_changes_to_files_that_are_not_lfs_pointers() {
    let w = world();
    fs::write(w.checkout.path.join(".gitattributes"), "*.txt filter=lfs\n").unwrap();
    fs::write(w.checkout.path.join("a.txt"), "changed\n").unwrap();
    let patch = diff_checkout_vs_base(&w.checkout, "main").unwrap().patch;
    assert!(patch.contains("+changed"), "{patch}");
    assert!(!patch.contains("LFS object changed"), "{patch}");
}

#[test]
fn reserved_branch_names_are_refused() {
    let w = world();
    for name in [
        "HEAD",
        "head",
        "FETCH_HEAD",
        "ORIG_HEAD",
        "@",
        "a/HEAD.lock",
    ] {
        assert!(
            create_worktree_checkout(&w.repo, &w.tmp.path().join("wt"), name, "main").is_err(),
            "{name}"
        );
    }
    assert!(!w.repo.join(".git/refs/heads/HEAD").exists());
}

#[test]
fn diff_works_in_repositories_without_a_main_branch() {
    let tmp = TempDir::new().unwrap();
    // Scratch with an unborn branch and an untracked file.
    let root = tmp.path().join("scratch");
    let fresh = init_scratch_checkout(&root, "fresh").unwrap();
    fs::write(fresh.path.join("n.txt"), "new\n").unwrap();
    let patch = diff_checkout_vs_base(&fresh, "main").unwrap().patch;
    assert!(patch.contains("+new"), "{patch}");
    // Scratch whose only branch is not called main.
    let other = init_scratch_checkout(&root, "other").unwrap();
    plain(&other.path, &["checkout", "-q", "-b", "trunk"]);
    fs::write(other.path.join("t.txt"), "t\n").unwrap();
    plain(&other.path, &["add", "."]);
    plain(&other.path, &["commit", "-q", "-m", "t"]);
    fs::write(other.path.join("u.txt"), "u\n").unwrap();
    let patch = diff_checkout_vs_base(&other, "main").unwrap().patch;
    assert!(patch.contains("+t") && patch.contains("+u"), "{patch}");
}

#[test]
fn repositories_that_borrow_objects_through_alternates_work() {
    // Alternates are honoured on purpose: `git clone --shared/--reference`
    // repositories cannot be read without them, and an alternate is data only.
    let tmp = TempDir::new().unwrap();
    let origin = repo(tmp.path());
    let clone = tmp.path().join("clone");
    plain(
        tmp.path(),
        &[
            "clone",
            "-q",
            "--shared",
            origin.to_str().unwrap(),
            clone.to_str().unwrap(),
        ],
    );
    let clone = fs::canonicalize(clone).unwrap();
    assert!(clone.join(".git/objects/info/alternates").exists());
    let checkout = create_worktree_checkout(&clone, &tmp.path().join("wt"), "w", "main").unwrap();
    fs::write(checkout.path.join("a.txt"), "changed\n").unwrap();
    assert!(diff_checkout_vs_base(&checkout, "main")
        .unwrap()
        .patch
        .contains("+changed"));
}

#[test]
fn remote_urls_with_option_like_users_or_hosts_are_refused() {
    for bad in [
        "ssh://x@-oProxyCommand=touch%20/tmp/x/y",
        "ssh://-oProxyCommand=x@host/y",
        "ssh://-host/y",
        "https://-host/y",
        "https://user@-host/y",
        "-user@host:path",
        "git@-host:path",
        "ssh://host:22@-x/y",
    ] {
        assert!(RemoteUrl::parse(bad).is_err(), "{bad:?} must be rejected");
    }
    for ok in [
        "ssh://git@github.com:22/o/r",
        "https://user:pw@example.com/o/r",
        "git@github.com:o/r",
    ] {
        RemoteUrl::parse(ok).unwrap_or_else(|e| panic!("{ok}: {e}"));
    }
}
