//! What the generated Codex profile does in the real sandbox of Linux. Ignored by default: needs
//! codex, bubblewrap and git on Linux (`scripts/remote-real/Dockerfile` has them). Everything lies
//! in a temporary folder of the home folder: Codex leaves /tmp writable by itself.
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use switchyard_policies::{balanced_profile, SandboxPaths, SandboxPlatform};
use switchyard_proto::{AgentKind, WorkspaceKind};
use switchyard_runner::gitrec::{session_git, GitRecord, GitSession};
use switchyard_runner::host::{sandbox_files, SandboxRequest, StoredFolder};

struct Lab {
    _dir: tempfile::TempDir,
    home: PathBuf,
    data: PathBuf,
    session: GitSession,
}

fn git(dir: &Path, args: &[&str]) {
    let who = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
    let mut git = Command::new("git");
    let done = git.arg("-C").arg(dir).args(who).args(args).output();
    let done = done.unwrap();
    assert!(done.status.success(), "{args:?}: {done:?}");
}

/// A repository in a home folder, and a session with a worktree of it.
fn lab() -> Lab {
    let dir = tempfile::Builder::new()
        .prefix("codex-lab")
        .tempdir_in(std::env::var_os("HOME").unwrap())
        .unwrap();
    let home = dir.path().join("home");
    let repo = home.join("repo");
    let worktree = home.join("worktrees/repo-x");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("a.txt"), "one\n").unwrap();
    git(&repo, &["add", "a.txt"]);
    git(&repo, &["commit", "-q", "-m", "first"]);
    let at = worktree.to_str().unwrap();
    git(&repo, &["worktree", "add", "-q", "-b", "x", at]);
    let data = home.join(".local/share/switchyard");
    std::fs::create_dir_all(&data).unwrap();
    let session = GitSession {
        id: "5d0f8c3e-1b2a-4c4d-8e6f-7a8b9c0d1e2f".into(),
        path: at.into(),
        kind: WorkspaceKind::Worktree,
        repo: Some(repo.to_string_lossy().into()),
        graduated: false,
    };
    GitRecord::capture(&data, &session).unwrap();
    Lab {
        _dir: dir,
        home,
        data,
        session,
    }
}

impl Lab {
    /// As Core sees its own, on which no Runner has ever been.
    fn of_this_computer(&self) -> SandboxPaths {
        let run_dir = self.home.join(".local/state/switchyard-runner");
        let socket = self.data.join("core.sock");
        SandboxPaths::new(self.data.clone(), socket.clone(), PathBuf::new())
            .with_runner_dirs(vec![run_dir.clone()])
            .with_own_places(vec![self.data.clone(), socket, run_dir])
            .with_home(self.home.clone())
    }

    fn codex(&self, base: &SandboxPaths, folders: &[&Path], script: &str) -> Output {
        let places = session_git(&self.data, &self.session, SandboxPlatform::Linux);
        assert_eq!(places.gaps, Vec::<String>::new());
        let folders = folders.iter().map(|f| StoredFolder {
            path: f.to_string_lossy().into(),
            git: String::new(),
        });
        let request = SandboxRequest {
            agent: AgentKind::Codex,
            session_id: self.session.id.clone(),
            yard: "/usr/bin/yard".into(),
            agent_socket: self.home.join("agents/own.sock"),
            workspace: self.session.path.clone().into(),
            profile: balanced_profile(),
            folders: folders.collect(),
            extra_dirs: vec![],
            git_places: places.places,
            sandbox: true,
            read_only: false,
            model_is_chosen: false,
        };
        let launch = sandbox_files(request, base, &self.home).codex.unwrap();
        let own = self.home.parent().unwrap().join("codex-home");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(own.join("config.toml"), "").unwrap();
        let profile = own.join(format!("{}.config.toml", launch.profile_name));
        std::fs::write(profile, &launch.config_toml).unwrap();
        Command::new("codex")
            .env("CODEX_HOME", &own)
            .env("HOME", &self.home)
            .args(["sandbox", "-p", &launch.profile_name, "-P", "switchyard"])
            .args(["--enable", "network_proxy", "-C", &self.session.path])
            .args(["--", "sh", "-c", script])
            .output()
            .unwrap()
    }
}

/// The state an agent with an opened home folder can leave behind: an empty file where the Runner's
/// folder would be.
#[test]
#[ignore = "needs codex and bubblewrap on Linux"]
fn agents_start_where_a_file_was_left_in_place_of_the_runners_folder() {
    for home_is_open in [false, true] {
        let lab = lab();
        let base = lab.of_this_computer();
        let run_dir = lab.home.join(".local/state/switchyard-runner");
        std::fs::create_dir_all(run_dir.parent().unwrap()).unwrap();
        std::fs::write(&run_dir, "").unwrap();
        let folders: &[&Path] = if home_is_open { &[&lab.home] } else { &[] };
        let new = lab.home.join("new.txt");
        let script = format!(
            "echo x > '{}/run.sock'; echo hi > '{}'; echo ended",
            run_dir.display(),
            new.display()
        );
        let out = lab.codex(&base, folders, &script);
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(said.contains("ended"), "open: {home_is_open}: {out:?}");
        assert_eq!(new.exists(), home_is_open);
        assert!(!run_dir.join("run.sock").exists());
    }
}
