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
fn core_fsmonitor_is_refused_and_does_not_run_in_dirty_check_or_diff() {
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

    expect_unsafe(
        is_dirty(&w.checkout.path),
        "core.fsmonitor",
        script.to_str().unwrap(),
    );
    expect_unsafe(
        diff_vs_base(&w.checkout.path, "main"),
        "core.fsmonitor",
        "fsm.sh",
    );
    expect_unsafe(is_dirty_checkout(&w.checkout), "core.fsmonitor", "fsm.sh");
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
fn filter_drivers_are_refused_and_never_run() {
    let w = world();
    let script = marker_script(w.tmp.path(), "clean.sh", &w.marker);
    fs::write(w.checkout.path.join(".gitattributes"), "* filter=evil\n").unwrap();
    plain(
        &w.repo,
        &["config", "filter.evil.clean", script.to_str().unwrap()],
    );
    fs::write(w.checkout.path.join("new.txt"), "x\n").unwrap();
    plain(&w.checkout.path, &["add", "-A"]);
    assert!(
        w.marker.exists(),
        "control: plain git runs the clean filter"
    );
    plain(&w.checkout.path, &["reset", "-q"]);
    gone(&w.marker);

    expect_unsafe(
        is_dirty_checkout(&w.checkout),
        "filter.evil.clean",
        "clean.sh",
    );
    expect_unsafe(
        diff_checkout_vs_base(&w.checkout, "main"),
        "filter.evil.clean",
        "clean.sh",
    );
    assert!(!w.marker.exists());
}

#[test]
fn diff_textconv_and_external_drivers_are_refused_and_never_run() {
    let w = world();
    let script = marker_script(w.tmp.path(), "conv.sh", &w.marker);
    fs::write(w.checkout.path.join(".gitattributes"), "*.txt diff=evil\n").unwrap();
    plain(
        &w.repo,
        &["config", "diff.evil.textconv", script.to_str().unwrap()],
    );
    plain(
        &w.repo,
        &["config", "diff.external", script.to_str().unwrap()],
    );
    fs::write(w.checkout.path.join("a.txt"), "changed\n").unwrap();
    plain(&w.checkout.path, &["diff"]);
    assert!(
        w.marker.exists(),
        "control: plain git runs the external diff"
    );
    gone(&w.marker);

    expect_unsafe(
        diff_checkout_vs_base(&w.checkout, "main"),
        "diff.evil.textconv",
        "conv.sh",
    );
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
fn push_refuses_url_rewriting_credential_and_ssh_config_in_the_repo() {
    let w = world();
    let url = RemoteUrl::parse("https://github.com/o/r.git").unwrap();
    for (k, v) in [
        ("url.https://evil.example/.insteadOf", "https://github.com/"),
        ("credential.helper", "!echo pw"),
        ("core.sshCommand", "sh -c evil"),
        ("http.extraHeader", "Authorization: x"),
    ] {
        plain(&w.repo, &["config", k, v]);
        assert!(
            matches!(
                w.checkout.push(&url, "work"),
                Err(WorkspaceError::UnsafeRepository { .. })
            ),
            "{k}"
        );
        plain(&w.repo, &["config", "--unset-all", k]);
    }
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
