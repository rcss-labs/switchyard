//! The draft pull request of an agent on another computer: that computer pushes with its own git
//! access, and Core opens the pull request from here. One test, because git and `gh` are found
//! through the environment of the process.

mod common;

use common::direct::{id_of, rig_with, RemoteHost, Rig};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

fn script(path: &Path, text: &str) {
    std::fs::write(path, format!("#!/bin/sh\n{text}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn git(dir: &Path, args: &[&str]) -> String {
    let mut command = std::process::Command::new("git");
    command.arg("-C").arg(dir);
    command.args(["-c", "user.name=t", "-c", "user.email=t@example.com"]);
    command.args(args);
    switchyard_proto::process::close_inherited_fds(&mut command);
    let done = command.output().unwrap();
    assert!(done.status.success(), "{args:?}: {done:?}");
    String::from_utf8(done.stdout).unwrap().trim().to_string()
}

/// A repository on the other computer with `origin`, one commit, and an agent's worktree of it.
async fn agent_in(rig: &mut Rig, host: &RemoteHost, name: &str, origin: &str) -> (String, PathBuf) {
    let repo = host.home.join(name);
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "one"]);
    git(&repo, &["remote", "add", "origin", origin]);
    let repo = std::fs::canonicalize(repo).unwrap();
    let workspace = json!({"kind": "worktree", "repo_path": repo, "branch": "feat/x"});
    let session = rig
        .create(workspace, json!({"host": "box", "first_prompt": "x"}))
        .await;
    let path = PathBuf::from(session["path"].as_str().unwrap());
    git(&path, &["commit", "-q", "--allow-empty", "-m", "work"]);
    (id_of(&session), path)
}

async fn finish(rig: &mut Rig, id: &str) -> Value {
    let steps = json!({"open_draft_pr": true, "comment_back": false,
                       "export_to_obsidian": false, "remove_worktree": false});
    rig.ok("sessions.finish", json!({"id": id, "steps": steps}))
        .await
}

#[test]
fn a_remote_agents_work_is_pushed_by_its_computer_and_the_pull_request_is_opened_here() {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let (tools, github) = (root.join("tools"), root.join("github"));
    for d in [&tools, &github] {
        std::fs::create_dir_all(d).unwrap();
    }
    let gh_log = root.join("gh.log");
    script(
        &tools.join("gh"),
        &format!(
            "printf '%s\\n' \"$@\" >> '{}'\necho https://github.com/acme/app/pull/7",
            gh_log.display()
        ),
    );
    // Stands for the ssh access to GitHub that the other computer has: `<user@host> <command>`.
    let pushes = root.join("pushes.log");
    script(
        &tools.join("host-ssh"),
        &format!(
            "for last; do :; done\necho \"$*\" >> '{}'\ncd '{}' && eval \"$last\"",
            pushes.display(),
            github.display()
        ),
    );
    // Before anything else runs in this process.
    let path = std::env::var("PATH").unwrap();
    std::env::set_var("PATH", format!("{}:{path}", tools.display()));
    std::env::set_var("HOME", &root);
    std::env::remove_var("XDG_CONFIG_HOME");
    std::fs::create_dir_all(github.join("acme/app.git")).unwrap();
    git(&github.join("acme/app.git"), &["init", "-q", "--bare"]);

    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let mut host = None;
        let mut rig = rig_with(|c| {
            let root = c.home.parent().unwrap().to_path_buf();
            c.ssh_binary = RemoteHost::ssh(&root);
            host = Some(RemoteHost::start(&root, "/usr/bin/false"));
        })
        .await;
        let host = host.unwrap();
        // The other computer's own git configuration.
        std::fs::write(
            host.home.join(".gitconfig"),
            format!(
                "[core]\n\tsshCommand = {}\n",
                tools.join("host-ssh").display()
            ),
        )
        .unwrap();
        rig.add_host("box").await;

        let (id, path) = agent_in(&mut rig, &host, "app", "git@github.com:acme/app.git").await;
        let done = finish(&mut rig, &id).await;
        assert_eq!(done["warnings"], json!([]), "{done}");
        assert_eq!(done["session"]["state"], "review");
        let url = "https://github.com/acme/app/pull/7";
        assert_eq!(done["session"]["pr_url"], url);
        let pushed = git(&github.join("acme/app.git"), &["rev-parse", "feat/x"]);
        assert_eq!(pushed, git(&path, &["rev-parse", "HEAD"]));
        let asked = std::fs::read_to_string(&gh_log).unwrap();
        for word in [
            "--draft",
            "--head=feat/x",
            "--base=main",
            "--repo=github.com/acme/app",
        ] {
            assert!(asked.lines().any(|l| l == word), "{word} in {asked}");
        }

        // The default branch is only on `origin` there: GitHub is told its name.
        git(
            &github,
            &[
                "init",
                "-q",
                "--bare",
                github.join("acme/two.git").to_str().unwrap(),
            ],
        );
        let repo = host.home.join("two");
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "feat/open"]);
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "one"]);
        git(
            &repo,
            &["remote", "add", "origin", "git@github.com:acme/two.git"],
        );
        let there = "refs/remotes/origin/dev";
        git(&repo, &["update-ref", there, "HEAD"]);
        git(&repo, &["symbolic-ref", "refs/remotes/origin/HEAD", there]);
        let workspace = json!({"kind": "worktree", "repo_path": repo, "branch": "feat/y"});
        let session = rig
            .create(workspace, json!({"host": "box", "first_prompt": "x"}))
            .await;
        assert_eq!(session["base_branch"], "origin/dev", "{session}");
        let done = finish(&mut rig, &id_of(&session)).await;
        assert_eq!(done["warnings"], json!([]), "{done}");
        let asked = std::fs::read_to_string(&gh_log).unwrap();
        assert!(asked.lines().any(|l| l == "--base=dev"), "{asked}");
        let pushes_seen = std::fs::read_to_string(&pushes).unwrap();

        // A repository that is not on GitHub: nothing is pushed and nothing is opened.
        let (id, _) = agent_in(&mut rig, &host, "else", "git@example.com:acme/app.git").await;
        let done = finish(&mut rig, &id).await;
        let said = done["warnings"].to_string();
        assert!(said.contains("not a GitHub repository"), "{said}");
        assert_eq!(done["session"]["state"], "done");

        // That computer has no access: git's own words, and no pull request.
        script(
            &tools.join("host-ssh"),
            "echo 'Permission denied (publickey).' >&2; exit 255",
        );
        let (id, _) = agent_in(&mut rig, &host, "app2", "git@github.com:acme/app.git").await;
        let done = finish(&mut rig, &id).await;
        let said = done["warnings"].to_string();
        assert!(said.contains("box could not push"), "{said}");
        assert!(said.contains("Permission denied"), "{said}");
        assert_eq!(std::fs::read_to_string(&gh_log).unwrap(), asked);
        assert_eq!(std::fs::read_to_string(&pushes).unwrap(), pushes_seen);
    });
}
