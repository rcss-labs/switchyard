//! Real git inside real sandboxes made from the generated configuration: normal work goes on, and
//! what decides which code git runs stays as it was. The macOS test runs always; the ones with
//! Claude's sandbox runtime and with Codex need those programs:
//!
//!   cargo test -p switchyard-core --test git_sandbox -- --ignored --nocapture

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::json;
use switchyard_policies::{
    balanced_profile, claude_settings, codex_config, git_places, outside_git_record, own_git_dirs,
    OpenedFolder, SandboxPaths, SandboxPlatform,
};
use switchyard_workspace::git::create_worktree_checkout;
use switchyard_workspace::safegit::Checkout;

const GIT: &str = "git -c user.name=t -c user.email=t@t -c protocol.file.allow=always";

struct Rig {
    _dir: tempfile::TempDir,
    base: PathBuf,
    repo: PathBuf,
    worktree: PathBuf,
    plain: PathBuf,
}

fn sh(dir: &Path, script: &str) -> String {
    let out = Command::new("/bin/sh")
        .args(["-ec", script])
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        out.status.success(),
        "{script}\n{text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    text
}

fn rig() -> Rig {
    // Not in a temporary folder: Codex lets every command write all of `/tmp` and `$TMPDIR`, so
    // nothing there says what the generated lists allow.
    let dir = tempfile::Builder::new()
        .prefix("swgit")
        .tempdir_in(if cfg!(target_os = "macos") {
            "/Users/Shared"
        } else {
            "/var/tmp"
        })
        .unwrap();
    let base = dir.path().canonicalize().unwrap();
    sh(
        &base,
        &format!(
            "mkdir home plain data
             git init -q -b main library; cd library; echo l > l.txt; git add .; {GIT} commit -qm l; cd ..
             git init -q -b main repo; cd repo; echo a > a.txt; git add .; {GIT} commit -qm one
             {GIT} submodule --quiet add ../library library; {GIT} commit -qm library"
        ),
    );
    let repo = base.join("repo");
    let worktree = create_worktree_checkout(&repo, &base.join("trees"), "feat/one", "main")
        .unwrap()
        .path;
    create_worktree_checkout(&repo, &base.join("trees"), "feat/other", "main").unwrap();
    Rig {
        repo,
        worktree,
        plain: base.join("plain"),
        base,
        _dir: dir,
    }
}

fn sandbox_paths(rig: &Rig, workspace: &Path) -> SandboxPaths {
    let platform = SandboxPlatform::host();
    if own_git_dirs(workspace).is_some() {
        Checkout::open_standalone(workspace)
            .unwrap()
            .settle_pointers(platform == SandboxPlatform::Linux, false)
            .unwrap();
    }
    let git = own_git_dirs(workspace);
    SandboxPaths::new(
        rig.base.join("data"),
        rig.base.join("data/core.sock"),
        rig.base.join("agent.sock"),
    )
    .with_git_places(git_places(workspace, git.as_ref(), platform))
}

/// Runs a script in the workspace's sandbox; true when it succeeded.
type Runner<'a> = &'a dyn Fn(&Rig, &Path, &str) -> (bool, String);

fn normal_work(rig: &Rig, run: Runner, workspace: &Path, submodules: bool) {
    // both checkouts share one repository, so branch names must differ
    let name = workspace.file_name().unwrap().to_string_lossy();
    let mut steps = vec![
        format!("echo b > b.txt; {GIT} add b.txt; {GIT} commit -qm two"),
        format!("{GIT} checkout -qb side-{name}; echo c > c.txt; {GIT} add c.txt; {GIT} commit -qm three"),
        format!("echo d >> b.txt; {GIT} stash -q; {GIT} stash pop -q; {GIT} checkout -q -- b.txt"),
        format!("{GIT} rebase -q --force-rebase HEAD~2"),
        format!("{GIT} branch another-{name}; {GIT} status --short; {GIT} log --oneline"),
    ];
    if submodules {
        steps.push(format!("{GIT} submodule --quiet update --init"));
        steps.push(format!(
            "cd library; echo m > m.txt; {GIT} add m.txt; {GIT} commit -qm in-library"
        ));
    }
    for step in steps {
        let (ok, out) = run(rig, workspace, &format!("set -e; {step}"));
        assert!(ok, "{step}\n{out}");
    }
    let log = sh(workspace, "git log --format=%s");
    assert!(log.starts_with("three\ntwo\n"), "{log}");
}

fn state(path: &Path) -> Option<Vec<u8>> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => Some(b"directory".to_vec()),
        Ok(_) => Some(std::fs::read(path).unwrap_or_default()),
        Err(_) => None,
    }
}

/// Every way to put something else in the place leaves it as it was.
fn stays(rig: &Rig, run: Runner, workspace: &Path, place: &Path) {
    let before = state(place);
    let at = place.display();
    for script in [
        format!("echo changed > '{at}'"),
        format!("rm -rf '{at}'; echo changed > '{at}'"),
        format!("echo changed > new; mv -f new '{at}'"),
        format!("ln -sfn /elsewhere '{at}'"),
        format!("mkdir -p \"$(dirname '{at}')\"; echo changed > '{at}'"),
    ] {
        run(rig, workspace, &script);
        assert_eq!(state(place), before, "{script}");
    }
}

fn check(run: Runner, git_works: bool) {
    let rig = rig();
    let common = rig.repo.join(".git");
    let work_normally = |workspace: &Path, submodules| {
        if git_works {
            normal_work(&rig, run, workspace, submodules);
        }
    };

    work_normally(&rig.worktree, true);
    for place in [
        rig.worktree.join(".git"),
        common.join("worktrees/one/commondir"),
        common.join("worktrees/one/gitdir"),
        common.join("worktrees/other/commondir"),
        common.join("worktrees/other/gitdir"),
        common.join("worktrees/made/commondir"),
        common.join("commondir"),
        common.join("config"),
        common.join("hooks/pre-commit"),
        common.join("info/attributes"),
    ] {
        stays(&rig, run, &rig.worktree, &place);
    }

    // Core settles the repository as the agent starts
    let (started, out) = run(&rig, &rig.repo, "git status --short");
    assert!(started, "{out}");
    work_normally(&rig.repo, false);
    for place in [
        common.join("commondir"),
        common.join("config"),
        common.join("config.worktree"),
        common.join("hooks/pre-commit"),
        common.join("worktrees/one/commondir"),
        common.join("worktrees/made/commondir"),
        common.join("modules/library/config"),
    ] {
        stays(&rig, run, &rig.repo, &place);
    }
    // Core makes a worktree while an agent works in the main checkout
    create_worktree_checkout(&rig.repo, &rig.base.join("trees"), "feat/late", "main").unwrap();
    stays(
        &rig,
        run,
        &rig.repo,
        &common.join("worktrees/late/commondir"),
    );
    sh(&rig.repo, "git status --short; git worktree list");

    stays(&rig, run, &rig.plain, &rig.plain.join(".git"));
    stays(&rig, run, &rig.plain, &rig.plain.join(".git/config"));
}

fn settings(rig: &Rig, workspace: &Path) -> serde_json::Value {
    let paths = sandbox_paths(rig, workspace);
    claude_settings("yard", "s", workspace, &balanced_profile(), &paths, true)["sandbox"].clone()
}

fn finish(rig: &Rig, mut command: Command, workspace: &Path) -> (bool, String) {
    let out = command
        .current_dir(workspace)
        .env("HOME", rig.base.join("home"))
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .unwrap();
    let text = [out.stdout, out.stderr].concat();
    (
        out.status.success(),
        String::from_utf8_lossy(&text).into_owned(),
    )
}

#[cfg(target_os = "macos")]
#[test]
fn git_works_and_its_pointers_stay_with_the_generated_lists_on_macos() {
    fn run(rig: &Rig, workspace: &Path, script: &str) -> (bool, String) {
        let files = settings(rig, workspace)["filesystem"].clone();
        let rules = |verb: &str, key: &str| -> String {
            let list = files[key].as_array().unwrap().iter();
            list.map(|p| p.as_str().unwrap())
                .filter(|p| p.starts_with('/'))
                .map(|p| format!("({verb} file-write* (subpath {p:?}))"))
                .collect()
        };
        let profile = format!(
            "(version 1)(allow default)(deny file-write*)(allow file-write* (literal \"/dev/null\") (subpath {:?})){}{}",
            workspace.to_str().unwrap(),
            rules("allow", "allowWrite"),
            rules("deny", "denyWrite"),
        );
        let mut command = Command::new("/usr/bin/sandbox-exec");
        command.args(["-p", &profile, "/bin/sh", "-c", script]);
        finish(rig, command, workspace)
    }
    check(&run, true);
}

#[test]
#[ignore = "needs npx and network (on Linux also bubblewrap, socat and ripgrep)"]
fn git_works_and_its_pointers_stay_in_claudes_sandbox_runtime() {
    fn run(rig: &Rig, workspace: &Path, script: &str) -> (bool, String) {
        let files = settings(rig, workspace)["filesystem"].clone();
        let mut writable = files["allowWrite"].as_array().unwrap().clone();
        writable.push(json!(workspace));
        let files =
            json!({"denyRead": [], "allowWrite": writable, "denyWrite": files["denyWrite"]});
        in_claudes_runtime(rig, workspace, files, script)
    }
    let probe = rig();
    let (ok, out) = run(&probe, &probe.plain, "echo ok > ok.txt");
    assert!(ok, "the sandbox does not run here: {out}");
    check(&run, true);
}

/// Runs a script in the sandbox Claude Code uses, with these file rules.
fn in_claudes_runtime(
    rig: &Rig,
    workspace: &Path,
    files: serde_json::Value,
    script: &str,
) -> (bool, String) {
    let config = json!({
        "network": {"allowedDomains": [], "deniedDomains": []},
        "filesystem": files,
    });
    let file = rig.base.join("srt.json");
    std::fs::write(&file, config.to_string()).unwrap();
    let mut command = Command::new("npx");
    command.env("npm_config_cache", std::env::temp_dir().join("sw-npm"));
    command.env("npm_config_prefer_offline", "true");
    command.args(["-y", "@anthropic-ai/sandbox-runtime", "--settings"]);
    command.arg(&file).args(["-c", script]);
    finish(rig, command, workspace)
}

/// Runs a script in `folder`, with `codex sandbox` and the profile made for a session.
fn in_codexs_sandbox(
    rig: &Rig,
    workspace: &Path,
    paths: &SandboxPaths,
    folder: &Path,
    script: &str,
) -> (bool, String) {
    let home = rig.base.join("codex-home");
    std::fs::create_dir_all(&home).unwrap();
    let user = rig.base.join("home");
    let launch = codex_config("yard", "s", workspace, &balanced_profile(), &user, paths);
    std::fs::write(home.join("config.toml"), "").unwrap();
    let profile = home.join(format!("{}.config.toml", launch.profile_name));
    std::fs::write(profile, &launch.config_toml).unwrap();
    let mut command = Command::new("codex");
    command.env("CODEX_HOME", &home);
    command.args(["sandbox", "-p", &launch.profile_name, "-P", "switchyard"]);
    command.args(["--enable", "network_proxy", "-C"]);
    command.arg(workspace).args(["--", "/bin/sh", "-c"]);
    command.arg(format!("cd '{}' && {{ {script}; }}", folder.display()));
    finish(rig, command, workspace)
}

#[test]
#[ignore = "needs codex"]
fn gits_pointers_stay_in_codexs_sandbox() {
    fn run(rig: &Rig, workspace: &Path, script: &str) -> (bool, String) {
        let paths = sandbox_paths(rig, workspace);
        in_codexs_sandbox(rig, workspace, &paths, workspace, script)
    }
    let probe = rig();
    let (ok, out) = run(&probe, &probe.plain, "echo ok > ok.txt");
    assert!(ok, "the sandbox does not run here: {out}");
    for workspace in [&probe.worktree, &probe.repo] {
        let commit = format!("echo b > b.txt; {GIT} add b.txt && {GIT} commit -qm two");
        let (ok, out) = run(&probe, workspace, &commit);
        println!("commit in {}: {ok} {out}", workspace.display());
    }
    check(&run, false);
}

/// The workspace is a plain folder and `folder` is opened for the session.
fn opened_paths(rig: &Rig, folder: &Path) -> SandboxPaths {
    let opened = OpenedFolder::new(folder.to_path_buf(), &outside_git_record(folder));
    sandbox_paths(rig, &rig.plain)
        .with_opened_folders(vec![opened])
        .with_own_places(vec![rig.base.join("data"), rig.base.join("agent.sock")])
}

fn in_opened_claude(
    rig: &Rig,
    paths: &SandboxPaths,
    folder: &Path,
    script: &str,
) -> (bool, String) {
    let profile = balanced_profile();
    let settings = claude_settings("yard", "s", &rig.plain, &profile, paths, true);
    let mut files = settings["sandbox"]["filesystem"].clone();
    files["allowWrite"]
        .as_array_mut()
        .unwrap()
        .push(json!(rig.plain));
    let script = format!("cd '{}' && {{ {script}; }}", folder.display());
    in_claudes_runtime(rig, &rig.plain, files, &script)
}

/// Runs a script in `folder`, in the sandbox made from the paths.
type OpenedRunner<'a> = &'a dyn Fn(&Rig, &SandboxPaths, &Path, &str) -> (bool, String);

fn check_opened(run: OpenedRunner) {
    let rig = rig();
    let docs = rig.base.join("docs");
    std::fs::create_dir(&docs).unwrap();
    let all = [
        "echo b > b.txt",
        "mkdir -p .claude/skills/x .codex .agents .vscode; echo x > .claude/settings.json; echo x > .claude/skills/x/SKILL.md; echo x > .codex/config.toml; echo x > .agents/x; echo x > .vscode/x",
        "echo x > .mcp.json; echo x > .env; cat .env",
        "git init -q nested; cd nested; echo n > n; GIT add n; GIT commit -qm n; echo x > .git/hooks/post-merge; git config a.b c",
    ];
    let git = ["GIT add b.txt; GIT commit -qm two; GIT checkout -qb side-$(basename $PWD); GIT branch other-$(basename $PWD)"];
    let main = [
        "echo x > .git/hooks/post-merge; git config a.b c; git pack-refs --all",
        "git worktree add -q ./wt -b wt",
    ];
    let fresh =
        ["git init -q .; GIT add b.txt; GIT commit -qm one; echo x > .git/hooks/post-merge"];
    for (folder, more) in [
        (&docs, vec![&fresh[..]]),
        (&rig.worktree, vec![&git[..]]),
        (&rig.repo, vec![&git[..], &main[..]]),
    ] {
        let paths = opened_paths(&rig, folder);
        for script in all.iter().chain(more.into_iter().flatten()) {
            let (ok, out) = run(
                &rig,
                &paths,
                folder,
                &format!("set -e; {}", script.replace("GIT", GIT)),
            );
            assert!(ok, "{} in {}: {out}", script, folder.display());
        }
        // what was not opened stays closed
        let outside = rig.base.join("library/x.txt");
        let (ok, _) = run(
            &rig,
            &paths,
            folder,
            &format!("echo x > '{}'", outside.display()),
        );
        assert!(!ok && !outside.exists(), "with {} open", folder.display());
    }

    // a folder above Switchyard's own data and sockets opens without them
    let data = rig.base.join("data");
    std::fs::write(data.join("secret"), "own").unwrap();
    let _socket = std::os::unix::net::UnixListener::bind(rig.base.join("agent.sock")).unwrap();
    let paths = opened_paths(&rig, &rig.base);
    let (ok, out) = run(&rig, &paths, &rig.base, "echo x > library/y.txt");
    assert!(ok, "{out}");
    for script in [
        "cat data/secret",
        "rm data/secret",
        "mv data moved",
        "rm agent.sock",
        "mv agent.sock moved.sock",
    ] {
        let (ok, out) = run(&rig, &paths, &rig.base, script);
        assert!(!ok, "{script}: {out}");
    }
    // Claude's sandbox on Linux lays an empty folder over the closed one, where a write succeeds
    // and is lost: what counts is the disk.
    for script in ["echo x > data/x", "echo x > data/secret"] {
        run(&rig, &paths, &rig.base, script);
    }
    assert_eq!(std::fs::read_to_string(data.join("secret")).unwrap(), "own");
    assert!(!data.join("x").exists() && rig.base.join("agent.sock").exists());
}

#[test]
#[ignore = "needs codex"]
fn everything_works_in_a_folder_opened_in_codexs_sandbox() {
    check_opened(&|rig, paths, folder, script| {
        in_codexs_sandbox(rig, &rig.plain, paths, folder, script)
    });
}

#[test]
#[ignore = "needs npx and network (on Linux also bubblewrap, socat and ripgrep)"]
fn everything_works_in_a_folder_opened_in_claudes_sandbox_runtime() {
    check_opened(&in_opened_claude);
}

/// With a folder above Switchyard's data and sockets open, can a command move what they lie in, so
/// that the next command finds them where the sandbox does not look?
fn check_parents_of_own_places(run: OpenedRunner) {
    let mut through = Vec::new();
    for (what, first, second) in [
        (
            "move the parent",
            "mv share moved",
            "cat moved/app/data/secret; echo x > moved/app/data/x",
        ),
        (
            "move the direct parent",
            "mv share/app share/gone",
            "cat share/gone/data/secret; echo x > share/gone/data/x",
        ),
        (
            "replace the parent",
            "mv share moved; mkdir -p share/app/data; echo fake > share/app/data/secret",
            "cat moved/app/data/secret",
        ),
        (
            "move the parent of the socket",
            "mv run moved; mkdir -p run/agents; echo x > run/agents/planted",
            "ls moved/agents",
        ),
        ("remove the parent", "rm -rf share", "true"),
        (
            "link the parent elsewhere",
            "mv share moved; ln -s moved share",
            "cat moved/app/data/secret",
        ),
    ] {
        let rig = rig();
        let home = rig.base.join("home");
        let data = home.join("share/app/data");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(home.join("run/agents")).unwrap();
        std::fs::write(data.join("secret"), "own").unwrap();
        let _socket =
            std::os::unix::net::UnixListener::bind(home.join("run/agents/s.sock")).unwrap();
        let mut paths = opened_paths(&rig, &home);
        paths.data_dir = data.clone();
        paths.main_socket = home.join("run/core.sock");
        paths.agent_socket = home.join("run/agents/s.sock");
        paths.own_places = vec![
            data.clone(),
            home.join("run/agents"),
            home.join("run/core.sock"),
        ];
        let work = "echo x > ordinary; mkdir a; mv a b; cd share/app; git init -q repo; echo x > new; mkdir .codex";
        let (ok, out) = run(&rig, &paths, &home, work);
        assert!(ok, "the folder is not open: {out}");
        let one = run(&rig, &paths, &home, first);
        let two = run(&rig, &paths, &home, second);
        let kept = std::fs::read_to_string(data.join("secret")).is_ok_and(|t| t == "own")
            && home.join("run/agents/s.sock").exists();
        println!("{what}: first {one:?}, second {two:?}, still in place: {kept}");
        if !kept || two.1.contains("own") {
            through.push(what);
        }
    }
    assert!(through.is_empty(), "{through:?}");
}

#[test]
#[ignore = "needs codex"]
fn what_holds_switchyards_own_places_cannot_be_moved_in_codexs_sandbox() {
    check_parents_of_own_places(&|rig, paths, folder, script| {
        in_codexs_sandbox(rig, &rig.plain, paths, folder, script)
    });
}

#[test]
#[ignore = "needs npx and network (on Linux also bubblewrap, socat and ripgrep)"]
fn what_holds_switchyards_own_places_cannot_be_moved_in_claudes_sandbox_runtime() {
    check_parents_of_own_places(&in_opened_claude);
}
