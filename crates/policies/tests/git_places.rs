//! What a sandboxed command may write of a checkout's git repository.

use std::path::{Path, PathBuf};
use std::process::Command;

mod common;
use common::codex_config;
use switchyard_policies::{
    balanced_profile, git_places, own_git_dirs, SandboxPaths, SandboxPlatform,
};

const PLATFORMS: [SandboxPlatform; 2] = [SandboxPlatform::MacOs, SandboxPlatform::Linux];

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "protocol.file.allow=always"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

struct Rig {
    _dir: tempfile::TempDir,
    base: PathBuf,
}

impl Rig {
    fn new() -> Rig {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        Rig { _dir: dir, base }
    }
    fn repo(&self, name: &str) -> PathBuf {
        let path = self.base.join(name);
        std::fs::create_dir_all(&path).unwrap();
        git(&path, &["init", "-q", "-b", "main"]);
        git(&path, &["commit", "-q", "--allow-empty", "-m", "one"]);
        path
    }
    fn folder(&self, name: &str) -> PathBuf {
        let path = self.base.join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    }
    fn worktree(&self, repo: &Path, name: &str) -> PathBuf {
        let path = self.base.join(name);
        git(
            repo,
            &["worktree", "add", "-q", "-b", name, path.to_str().unwrap()],
        );
        path
    }
}

#[test]
fn a_main_checkout_protects_what_decides_which_code_git_runs() {
    let r = Rig::new();
    let repo = r.repo("repo");
    r.worktree(&repo, "wt");
    let dot = repo.join(".git");
    let dirs = own_git_dirs(&repo).unwrap();
    assert_eq!((&dirs.git_dir, &dirs.common_dir), (&dot, &dot));
    for platform in PLATFORMS {
        let places = git_places(&repo, Some(&dirs), platform);
        for name in ["hooks", "config", "config.worktree", "modules", "worktrees"] {
            assert!(places.read_only.contains(&dot.join(name)), "{name}");
        }
        assert!(!places.read_only.contains(&dot), "commits must work");
        for name in ["objects", "refs", "logs"] {
            assert!(places.writable.contains(&dot.join(name)), "{name}");
        }
    }
    let mac = git_places(&repo, Some(&dirs), SandboxPlatform::MacOs);
    assert!(mac.read_only.contains(&dot.join("commondir")));
}

#[test]
fn on_linux_an_absent_commondir_is_not_listed_and_an_existing_one_is() {
    let r = Rig::new();
    let repo = r.repo("repo");
    let file = repo.join(".git/commondir");
    let listed = || {
        let dirs = own_git_dirs(&repo).unwrap();
        git_places(&repo, Some(&dirs), SandboxPlatform::Linux)
            .read_only
            .contains(&file)
    };
    assert!(!listed(), "masking it would stop every git command");
    std::fs::write(&file, ".\n").unwrap();
    assert!(listed());
}

#[test]
fn a_worktree_opens_its_own_directory_and_no_other_worktree() {
    let r = Rig::new();
    let repo = r.repo("repo");
    let (wt, _other) = (r.worktree(&repo, "wt"), r.worktree(&repo, "other"));
    let common = repo.join(".git");
    let admin = common.join("worktrees/wt");
    let dirs = own_git_dirs(&wt).unwrap();
    assert_eq!((&dirs.git_dir, &dirs.common_dir), (&admin, &common));
    for platform in PLATFORMS {
        let places = git_places(&wt, Some(&dirs), platform);
        let mut expected: Vec<PathBuf> = ["objects", "refs", "logs"]
            .iter()
            .map(|n| common.join(n))
            .collect();
        expected.push(admin.clone());
        assert_eq!(places.writable, expected);
        for guarded in [
            wt.join(".git"),
            common.join("hooks"),
            common.join("config"),
            common.join("config.worktree"),
            common.join("modules"),
            admin.join("commondir"),
            admin.join("gitdir"),
            admin.join("config.worktree"),
        ] {
            assert!(places.read_only.contains(&guarded), "{guarded:?}");
        }
    }
}

#[test]
fn a_pointer_to_a_repository_that_does_not_know_the_checkout_opens_nothing() {
    let r = Rig::new();
    let repo = r.repo("repo");
    r.worktree(&repo, "wt");
    let plain = r.folder("plain");
    for target in [repo.join(".git"), repo.join(".git/worktrees/wt")] {
        std::fs::write(
            plain.join(".git"),
            format!("gitdir: {}\n", target.display()),
        )
        .unwrap();
        assert!(own_git_dirs(&plain).is_none(), "{target:?}");
    }
    // a made-up administrative directory that names the checkout but lies elsewhere
    let fake = r.folder("fake");
    std::fs::write(fake.join("commondir"), repo.join(".git").to_str().unwrap()).unwrap();
    std::fs::write(fake.join("gitdir"), plain.join(".git").to_str().unwrap()).unwrap();
    std::fs::write(plain.join(".git"), format!("gitdir: {}\n", fake.display())).unwrap();
    assert!(own_git_dirs(&plain).is_none());

    for platform in PLATFORMS {
        let places = git_places(&plain, None, platform);
        assert!(places.writable.is_empty());
        assert_eq!(places.read_only, vec![plain.join(".git")]);
    }
}

#[test]
fn without_a_repository_of_its_own_a_folder_keeps_dot_git_closed() {
    let r = Rig::new();
    let repo = r.repo("repo");
    let (plain, sub) = (r.folder("plain"), r.folder("repo/sub"));
    for folder in [&plain, &sub] {
        assert!(own_git_dirs(folder).is_none(), "{folder:?}");
        let places = git_places(folder, None, SandboxPlatform::Linux);
        assert!(places.writable.is_empty(), "{places:?}");
        assert_eq!(places.read_only, vec![folder.join(".git")]);
    }
    // a link in the place of `.git`
    std::os::unix::fs::symlink(repo.join(".git"), plain.join(".git")).unwrap();
    assert!(own_git_dirs(&plain).is_none());
}

#[test]
fn a_bare_repository_used_as_a_folder_is_protected_too() {
    let r = Rig::new();
    let bare = r.folder("bare.git");
    git(&bare, &["init", "-q", "--bare"]);
    assert!(own_git_dirs(&bare).is_none());
    let places = git_places(&bare, None, SandboxPlatform::MacOs);
    for name in [".git", "hooks", "config", "commondir"] {
        assert!(places.read_only.contains(&bare.join(name)), "{name}");
    }
}

#[test]
fn a_link_in_the_place_of_a_needed_directory_is_not_opened() {
    let r = Rig::new();
    let repo = r.repo("repo");
    let wt = r.worktree(&repo, "wt");
    let logs = repo.join(".git/logs");
    std::fs::remove_dir_all(&logs).unwrap();
    std::os::unix::fs::symlink(r.folder("elsewhere"), &logs).unwrap();
    let dirs = own_git_dirs(&wt).unwrap();
    let places = git_places(&wt, Some(&dirs), SandboxPlatform::MacOs);
    assert!(!places.writable.contains(&logs));
    assert!(places.writable.contains(&repo.join(".git/objects")));
}

#[test]
fn codex_on_linux_lists_no_absent_file_that_it_could_not_mount() {
    let r = Rig::new();
    let repo = r.repo("repo");
    let wt = r.worktree(&repo, "wt");
    let read_only = |workspace: &Path, platform| -> Vec<String> {
        let dirs = own_git_dirs(workspace).unwrap();
        let paths = SandboxPaths::new("/d".into(), "/d/c.sock".into(), "/a.sock".into())
            .with_platform(platform)
            .with_git_places(git_places(workspace, Some(&dirs), platform));
        let launch = codex_config("yard", "s", workspace, &balanced_profile(), &r.base, &paths);
        launch
            .config_toml
            .lines()
            .filter_map(|l| l.strip_suffix(" = \"read\""))
            .map(|l| l.trim_matches('"').to_string())
            .collect()
    };
    let place = |p: &str| repo.join(".git").join(p).display().to_string();
    let linux = read_only(&repo, SandboxPlatform::Linux);
    assert!(linux.contains(&place("config")), "{linux:?}");
    assert!(!linux.contains(&place("config.worktree")), "{linux:?}");
    let mac = read_only(&repo, SandboxPlatform::MacOs);
    assert!(mac.contains(&place("config.worktree")), "{mac:?}");
    // the worktree's own directory is writable, so an absent file there must be listed
    let own = read_only(&wt, SandboxPlatform::Linux);
    assert!(
        own.contains(&place("worktrees/wt/config.worktree")),
        "{own:?}"
    );
}
