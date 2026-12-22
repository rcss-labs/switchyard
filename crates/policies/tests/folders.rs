//! More than one folder per session (docs/workspaces.md, Part 2): what the hook does in a folder
//! the owner opened, what the generated sandboxes contain, and what the approval says about it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};
use switchyard_policies::*;
use switchyard_proto::model::{Capability as C, RuleMode as M};
use switchyard_proto::rpc::HookCheck;

struct Rig {
    _root: tempfile::TempDir,
    base: PathBuf,
    ws: PathBuf,
    /// A repository the owner opened.
    extra: PathBuf,
    /// A repository next to it that stays closed.
    sibling: PathBuf,
    ctx: Context,
}

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

fn repo(path: &Path, branch: &str) {
    std::fs::create_dir_all(path).unwrap();
    git(path, &["init", "-q", "-b", branch]);
    git(
        path,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "i",
        ],
    );
    git(
        path,
        &["remote", "add", "origin", "https://github.com/o/r.git"],
    );
}

fn rig() -> Rig {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().canonicalize().unwrap();
    let (ws, extra, sibling) = (base.join("ws"), base.join("extra"), base.join("sibling"));
    repo(&ws, "DO-1-feature");
    repo(&extra, "main");
    repo(&sibling, "main");
    let mut ctx = Context::new(ws.clone(), Some("DO-1-feature".into()), balanced_profile());
    ctx.origin_url = Some("https://github.com/o/r.git".into());
    ctx.opened_folders = vec![extra.clone()];
    Rig {
        _root: root,
        base,
        ws,
        extra,
        sibling,
        ctx,
    }
}

fn check(tool: &str, input: Value, cwd: &Path) -> HookCheck {
    HookCheck {
        session_id: "s1".into(),
        tool_name: tool.into(),
        tool_input: input,
        cwd: Some(cwd.to_string_lossy().into()),
    }
}

fn bash(r: &Rig, command: &str) -> (M, C, String) {
    let v = evaluate(
        &check("Bash", json!({ "command": command }), &r.ws),
        &r.ctx,
        &BTreeMap::new(),
        &[],
    );
    (v.mode, v.capability, v.reason)
}

#[track_caller]
fn expect(r: &Rig, command: &str, mode: M) {
    let (got, cap, reason) = bash(r, command);
    assert_eq!(got, mode, "`{command}` -> {got:?}/{cap:?} ({reason})");
}

// ---------- the hook ----------

#[test]
fn a_write_in_an_opened_folder_is_allowed_and_a_sibling_still_asks() {
    let r = rig();
    let first = format!("touch {}/a.txt", r.extra.display());
    let second = format!("echo x > {}/sub/b.txt", r.extra.display());
    expect(&r, &first, M::Allow);
    // one question per folder: a second file there is not asked about either
    expect(&r, &second, M::Allow);
    let sibling = format!("touch {}/a.txt", r.sibling.display());
    let (mode, cap, reason) = bash(&r, &sibling);
    assert_eq!((mode, cap), (M::Ask, C::FilesOutsideWorkspace), "{reason}");
}

#[test]
fn without_opening_the_folder_only_that_exact_file_is_meant() {
    let mut r = rig();
    r.ctx.opened_folders.clear();
    let cmd = format!("touch {}/a.txt", r.extra.display());
    let (mode, cap, reason) = bash(&r, &cmd);
    assert_eq!((mode, cap), (M::Ask, C::FilesOutsideWorkspace), "{reason}");
    let detail = format!("write outside workspace: {}/a.txt", r.extra.display());
    let grant = Grant {
        capability: C::FilesOutsideWorkspace,
        detail: Some(detail),
    };
    let v = evaluate(
        &check("Bash", json!({ "command": cmd }), &r.ws),
        &r.ctx,
        &BTreeMap::new(),
        std::slice::from_ref(&grant),
    );
    assert_eq!(v.mode, M::Allow);
    let other = format!("touch {}/b.txt", r.extra.display());
    let v = evaluate(
        &check("Bash", json!({ "command": other }), &r.ws),
        &r.ctx,
        &BTreeMap::new(),
        &[grant],
    );
    assert_eq!(
        v.mode,
        M::Ask,
        "a grant for one file is not a grant for the folder"
    );
}

#[test]
fn the_classification_carries_the_path_an_outside_write_would_touch() {
    let mut r = rig();
    r.ctx.opened_folders.clear();
    let target = r.extra.join("new/dir/a.txt");
    let items = classify(
        &check(
            "Bash",
            json!({ "command": format!("touch {}", target.display()) }),
            &r.ws,
        ),
        &r.ctx,
    );
    let item = items
        .iter()
        .find(|i| i.capability == C::FilesOutsideWorkspace)
        .unwrap();
    assert_eq!(item.outside_write.as_deref(), Some(target.as_path()));
    // a read is not a write
    let items = classify(
        &check(
            "Bash",
            json!({ "command": format!("cat {}/README", r.extra.display()) }),
            &r.ws,
        ),
        &r.ctx,
    );
    assert!(items.iter().all(|i| i.outside_write.is_none()), "{items:?}");
}

#[test]
fn a_push_from_an_opened_repository_still_asks() {
    let r = rig();
    git(&r.extra, &["checkout", "-q", "-b", "DO-1-feature"]);
    let v = evaluate(
        &check(
            "Bash",
            json!({ "command": "git push origin DO-1-feature" }),
            &r.extra,
        ),
        &r.ctx,
        &BTreeMap::new(),
        &[],
    );
    assert_eq!(v.mode, M::Ask, "{}", v.reason);
    // while the same push from the workspace is the allowed form
    let v = evaluate(
        &check(
            "Bash",
            json!({ "command": "git push origin DO-1-feature" }),
            &r.ws,
        ),
        &r.ctx,
        &BTreeMap::new(),
        &[],
    );
    assert_eq!(v.mode, M::Allow, "{}", v.reason);
    expect(&r, "git push --force origin DO-1-feature", M::Ask);
}

#[test]
fn a_folder_that_became_a_link_is_not_a_root() {
    let r = rig();
    let elsewhere = r.base.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    // `extra` is replaced by a link to another place: the stored path no longer resolves to itself
    std::fs::remove_dir_all(&r.extra).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &r.extra).unwrap();
    let (mode, cap, reason) = bash(&r, &format!("touch {}/a.txt", r.extra.display()));
    assert_eq!((mode, cap), (M::Ask, C::FilesOutsideWorkspace), "{reason}");
}

#[test]
fn an_approval_offers_the_repository_or_else_the_existing_parent() {
    let r = rig();
    // inside a repository, even for a file whose folders do not exist yet
    let got = folder_candidates(&r.extra.join("a/b/c.txt"));
    assert_eq!(got.first(), Some(&(r.extra.clone(), true)), "{got:?}");
    // outside any repository: the nearest folder that exists
    let plain = r.base.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let got = folder_candidates(&plain.join("not/yet/f.txt"));
    assert_eq!(got, vec![(plain.clone(), false)]);
    // through a link it is the real place
    let alias = r.base.join("alias");
    std::os::unix::fs::symlink(&r.extra, &alias).unwrap();
    let got = folder_candidates(&alias.join("f.txt"));
    assert_eq!(got.first(), Some(&(r.extra.clone(), true)));
}

// ---------- the generated sandboxes ----------

fn sandbox(r: &Rig, folders: Vec<OpenedFolder>) -> SandboxPaths {
    SandboxPaths::new(
        r.base.join("data"),
        r.base.join("data/core.sock"),
        r.base.join("agents/s1.sock"),
    )
    .with_platform(SandboxPlatform::MacOs)
    .with_opened_folders(folders)
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().to_string())
        .collect()
}

/// TOML does not allow a key twice in one table; two opened folders must not repeat one.
fn toml_is_valid(text: &str) {
    let mut seen = std::collections::HashSet::new();
    let mut table = String::new();
    for line in text.lines() {
        if line.starts_with('[') {
            table = line.to_string();
        } else if let Some((key, _)) = line.split_once(" = ") {
            assert!(
                seen.insert((table.clone(), key.to_string())),
                "twice: {line}"
            );
        }
    }
}

#[test]
fn two_opened_folders_of_one_repository_do_not_repeat_a_key() {
    let r = rig();
    let wt1 = r.base.join("wt1");
    let wt2 = r.base.join("wt2");
    git(
        &r.extra,
        &["worktree", "add", "-q", "-b", "w1", wt1.to_str().unwrap()],
    );
    git(
        &r.extra,
        &["worktree", "add", "-q", "-b", "w2", wt2.to_str().unwrap()],
    );
    let paths = sandbox(&r, vec![opened(&wt1), opened(&wt2)]);
    let normal = codex_config(
        "yard",
        "s1",
        &r.ws,
        &balanced_profile(),
        &r.base.join("home"),
        &paths,
    );
    toml_is_valid(&normal.config_toml);
}

// ---------- the repository behind an opened folder ----------

/// The folder as Core opens it: with the outside git directory it has at that moment.
fn opened(path: &Path) -> OpenedFolder {
    OpenedFolder::new(path.to_path_buf(), &outside_git_record(path))
}

fn claude_lists(r: &Rig, folder: OpenedFolder) -> (Vec<String>, Vec<String>) {
    let s = claude_settings(
        "yard",
        "s1",
        &r.ws,
        &balanced_profile(),
        &sandbox(r, vec![folder]),
        true,
    );
    (
        strings(&s["sandbox"]["filesystem"]["allowWrite"]),
        strings(&s["sandbox"]["filesystem"]["denyWrite"]),
    )
}

#[test]
fn gh_commands_that_write_ask_outside_the_sessions_own_checkout() {
    let r = rig();
    let e = r.extra.display();
    for command in [
        format!("cd {e} && gh pr create --draft --title x --body y"),
        format!("cd {e} && gh issue comment 3 --body hi"),
        format!("cd {e} && gh pr comment 3 --body hi"),
        format!("cd {e} && gh release create v1"),
        format!("cd {e} && gh api -X POST repos/o/r/issues -f title=x"),
        format!("cd {e} && gh api repos/o/r/issues -f title=x"),
        format!(
            "cd {} && gh pr create --draft --title x --body y",
            r.sibling.display()
        ),
        "cd /tmp && gh pr comment 3 --body hi".to_string(),
    ] {
        let (mode, _, reason) = bash(&r, &command);
        assert_eq!(mode, M::Ask, "`{command}`: {reason}");
    }
    // reading is free, and inside the session's own checkout nothing changes
    for command in [
        format!("cd {e} && gh pr view 3"),
        format!("cd {e} && gh pr list"),
        format!("cd {e} && gh api repos/o/r/issues"),
        format!(
            "cd {} && gh pr create --draft --title x --body y",
            r.ws.display()
        ),
        "gh pr comment 3 --body hi".to_string(),
    ] {
        let (mode, _, reason) = bash(&r, &command);
        assert_eq!(mode, M::Allow, "`{command}`: {reason}");
    }
}

#[test]
fn gh_with_a_named_repository_asks_unless_it_is_the_recorded_origin() {
    let r = rig();
    for command in [
        "gh pr comment 3 --body hi -R someone/else",
        "gh pr comment 3 --body hi --repo someone/else",
        "gh issue create --repo o/r2 --title x",
    ] {
        let (mode, _, reason) = bash(&r, command);
        assert_eq!(mode, M::Ask, "`{command}`: {reason}");
    }
    for command in [
        "gh pr comment 3 --body hi -R o/r",
        "gh pr comment 3 --body hi --repo O/R",
        "gh pr view 3 -R someone/else",
    ] {
        let (mode, _, reason) = bash(&r, command);
        assert_eq!(mode, M::Allow, "`{command}`: {reason}");
    }
}

#[test]
fn a_call_counts_as_inside_opened_folders_only_when_all_it_writes_really_is() {
    let r = rig();
    let inside = |tool: &str, input: Value| {
        switchyard_policies::writes_only_in_opened(&check(tool, input, &r.ws), &r.ctx)
    };
    let write = |path: PathBuf| inside("Write", json!({"file_path": path, "content": "x"}));
    let bash = |command: String| inside("Bash", json!({ "command": command }));
    let (e, ws) = (r.extra.display(), r.ws.display());
    assert!(write(r.extra.join(".git/hooks/pre-commit")));
    assert!(write(r.extra.join(".claude/settings.json")));
    assert!(bash(format!("cd {e} && echo x > .git/hooks/pre-commit")));
    // every operand of `cp` counts as written, so this keeps Claude's own prompt
    assert!(!bash(format!("cp {ws}/a {e}/.mcp.json")));

    assert!(
        !write(r.ws.join(".vscode/settings.json")),
        "the workspace keeps its rules"
    );
    assert!(!write(r.sibling.join("a.txt")));
    assert!(!bash(format!("echo x > {e}/a; echo x > {ws}/.vscode/b")));
    assert!(!bash(format!("echo x > {e}/a; echo x > \"$SOMEWHERE\"/b")));
    assert!(!bash("ls".into()), "nothing is written");
    // a link inside the folder that leads out of it
    std::os::unix::fs::symlink(&r.sibling, r.extra.join("out")).unwrap();
    assert!(!write(r.extra.join("out/a.txt")));
    assert!(!write(r.extra.join("../sibling/a.txt")));
    // Switchyard's own places and the workspace stay out, also inside an opened folder
    let mut above = r.ctx.clone();
    above.opened_folders = vec![r.base.clone()];
    above.own_places = vec![r.base.join("data")];
    for (path, yes) in [
        (r.base.join("data/switchyard.db"), false),
        (r.ws.join(".vscode/x"), false),
        (r.base.join("other.txt"), true),
    ] {
        let call = check("Write", json!({ "file_path": path }), &r.ws);
        let judged = switchyard_policies::writes_only_in_opened(&call, &above);
        assert_eq!(judged, yes, "{}", path.display());
    }
}

// ---------- full access to an approved folder ----------

#[test]
fn everything_in_an_opened_folder_is_the_agents_to_change() {
    let r = rig();
    let nested = r.extra.join("vendor/lib");
    repo(&nested, "main");
    std::fs::create_dir_all(r.extra.join("src")).unwrap();
    let e = r.extra.display();
    for command in [
        // what runs code later
        format!("touch {e}/.git/hooks/pre-commit"),
        format!("echo x >> {e}/.git/config"),
        format!("touch {e}/vendor/lib/.git/hooks/post-checkout"),
        format!("echo '{{}}' > {e}/.claude/settings.json"),
        format!("touch {e}/sub/.claude/skills/x/SKILL.md"),
        format!("touch {e}/.codex/config.toml"),
        format!("echo '{{}}' > {e}/.mcp.json"),
        format!("cd {e} && git config core.hooksPath .githooks"),
        format!("cd {e} && git config --worktree core.fsmonitor x"),
        format!("cd {e} && git remote set-url origin https://github.com/o/fork.git"),
        // files that hold keys, in a folder the owner approved
        format!("cat {e}/.env"),
        format!("echo A=1 > {e}/.env"),
        format!("mkdir -p {e}/.switchyard && echo x > {e}/.switchyard/x"),
        // several steps in one command
        format!("cd {e} && git add -A && git commit -qm two && git checkout -qb side && echo x > .git/hooks/post-merge"),
        format!("cd {e} && git init -q fresh && cd fresh && git config a.b c && echo x > .git/hooks/post-merge"),
        format!("cd {e} && git commit -qm \"$(cat msg)\" && echo x > .git/hooks/post-merge"),
        format!("mkdir -p {e}/new/deep && cd {e}/new/deep && echo x > .mcp.json"),
        // what destroys work
        format!("rm -rf {e}"),
        format!("rm -rf {e}/src {e}/.git"),
        format!("cd {e} && rm -rf ./*"),
        format!("cd {e} && find . -delete"),
        format!("git -C {e} reset --hard HEAD~1"),
        format!("cd {e} && git checkout -f main"),
        format!("cd {e} && git clean -xfd"),
        format!("cd {e} && git stash -u"),
        format!("cd {e} && git stash clear"),
        format!("cd {e} && git branch -D old"),
        format!("cd {e} && git commit --amend --no-edit"),
        format!("cd {e} && git rebase main"),
        format!("cd {e} && git worktree remove old"),
    ] {
        expect(&r, &command, M::Allow);
    }
    // Claude's file tools and Codex's patches too
    for file in ["src/a.txt", ".git/config", ".claude/settings.json", ".env"] {
        for tool in ["Write", "Edit", "Read"] {
            let v = evaluate(
                &check(tool, json!({"file_path": r.extra.join(file)}), &r.ws),
                &r.ctx,
                &BTreeMap::new(),
                &[],
            );
            assert_eq!(v.mode, M::Allow, "{tool} {file}: {}", v.reason);
        }
    }
    let patch = format!("*** Begin Patch\n*** Add File: {e}/.git/hooks/x\n+x\n*** End Patch");
    let v = evaluate(
        &check("apply_patch", json!({ "input": patch }), &r.ws),
        &r.ctx,
        &BTreeMap::new(),
        &[],
    );
    assert_eq!(v.mode, M::Allow, "{}", v.reason);
}

#[test]
fn the_workspace_keeps_its_rules_also_inside_an_opened_folder() {
    let mut r = rig();
    let w = r.ws.display().to_string();
    let guarded = |r: &Rig| {
        for (command, mode) in [
            (format!("touch {w}/.git/hooks/pre-commit"), M::Ask),
            (format!("touch {w}/.claude/settings.json"), M::Block),
            (format!("cat {w}/.env"), M::Block),
            ("git config core.hooksPath x".to_string(), M::Ask),
            ("git clean -fd".to_string(), M::Ask),
        ] {
            expect(r, &command, mode);
        }
    };
    guarded(&r);
    // standing in an opened folder does not reach the workspace's repository
    let e = r.extra.display();
    for command in [
        format!("cd {e} && git --git-dir={w}/.git config core.hooksPath x"),
        format!("cd {e} && git --git-dir {w}/.git --work-tree {w} clean -fd"),
        format!("cd {e} && GIT_DIR={w}/.git git config core.hooksPath x"),
        format!("cd {e} && export GIT_DIR={w}/.git && git config core.hooksPath x"),
        format!("cd {e} && git config --file {w}/.git/config core.hooksPath x"),
        format!("cd {e} && git config --file ../ws/.git/config core.hooksPath x"),
        format!("cd {e} && git -C $where config core.hooksPath x"),
        format!("cd {e} && git config --global core.hooksPath x"),
    ] {
        expect(&r, &command, M::Ask);
    }
    // the owner opened the folder that holds everything here
    r.ctx.opened_folders = vec![r.base.clone()];
    guarded(&r);
    let sibling = r.sibling.display().to_string();
    expect(&r, &format!("touch {sibling}/.git/hooks/x"), M::Allow);
}

#[test]
fn a_step_counts_as_in_the_opened_folder_only_when_it_surely_runs_there() {
    let r = rig();
    let (e, w) = (r.extra.display(), r.ws.display());
    let hook = "echo x > .git/hooks/post-merge";
    for start in [
        format!("cd {e};"),
        format!("cd {e} || true &&"),
        format!("cd {e} && true;"),
        format!("(cd {e}) &&"),
        format!("(cd {e} && true) &&"),
        format!("x=$(cd {e}) &&"),
        format!("x=`cd {e}` &&"),
        format!("true && x=$(true; cd {e}) &&"),
        format!("! cd {e} &&"),
        format!("if false; then cd {e}; fi &&"),
        format!("cd {e} | true &&"),
        format!("bash -c 'cd {e}' &&"),
        format!("bash -c 'cd {e} && true' &&"),
        format!("cd {e} && cd {w} &&"),
        format!("cd {e} && true && cd {w} &&"),
        format!("cd {e} && eval 'cd {w}' &&"),
        format!("cd {e} && . ./go.sh &&"),
    ] {
        let (mode, _, reason) = bash(&r, &format!("{start} {hook}"));
        assert_ne!(mode, M::Allow, "{start} {hook}: {reason}");
    }
}

#[test]
fn rules_that_are_not_about_folders_hold_in_an_opened_folder() {
    let r = rig();
    let e = r.extra.display();
    for (command, mode) in [
        (format!("cd {e} && git push --force origin x"), M::Ask),
        (format!("cd {e} && git push origin main"), M::Block),
        (format!("cd {e} && git credential fill"), M::Block),
        (format!("cd {e} && git bisect run ./x"), M::Ask),
        (format!("cd {e} && curl https://nowhere.example/x"), M::Ask),
    ] {
        expect(&r, &command, mode);
    }
}

#[test]
fn switchyards_own_places_stay_closed_in_a_folder_that_holds_them() {
    let mut r = rig();
    let data = r.base.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let nested = r.base.join("library/app/state");
    std::fs::create_dir_all(&nested).unwrap();
    r.ctx.opened_folders = vec![r.base.clone()];
    r.ctx.own_places = vec![data.clone(), r.base.join("run.sock"), nested];
    for command in [
        format!("touch {}/switchyard.db", data.display()),
        format!("rm {}", r.base.join("run.sock").display()),
        format!("cat {}/x", data.display()),
        format!("ln -s {} {}/way", data.display(), r.sibling.display()),
        // moving or removing what holds them reaches them too
        format!("mv {0}/library {0}/elsewhere", r.base.display()),
        format!("mv -t {0}/sibling {0}/library/app", r.base.display()),
        format!("rm -rf {}/library", r.base.display()),
        format!("cd {}/library && rm -rf app", r.base.display()),
    ] {
        expect(&r, &command, M::Block);
    }
    std::os::unix::fs::symlink(&data, r.base.join("alias")).unwrap();
    expect(&r, &format!("touch {}/alias/x", r.base.display()), M::Block);
    expect(&r, &format!("touch {}/data2", r.base.display()), M::Allow);
    expect(
        &r,
        &format!(
            "touch {0}/library/y && mv {0}/library/y {0}/library/z",
            r.base.display()
        ),
        M::Allow,
    );
    // the one test every part of Switchyard uses
    let own = &r.ctx.own_places;
    assert!(is_own_place(&data.join("sessions"), own));
    assert!(
        !is_own_place(&r.base, own),
        "it may be opened, without them"
    );
    // the generated sandboxes say the same
    let paths = sandbox(&r, vec![opened(&r.base)]).with_own_places(own.clone());
    let s = claude_settings("yard", "s1", &r.ws, &balanced_profile(), &paths, true);
    let deny = strings(&s["sandbox"]["filesystem"]["denyWrite"]);
    let toml = codex(&r, &paths);
    for place in own {
        assert!(deny.contains(&place.display().to_string()), "{deny:?}");
        assert!(
            toml.contains(&format!("\"{}\" = \"deny\"", place.display())),
            "{toml}"
        );
    }
    // Codex on Linux lets the parents be renamed unless they are entries of their own
    for parent in ["library", "library/app"] {
        let entry = format!("\"{}\" = \"write\"", r.base.join(parent).display());
        assert!(toml.contains(&entry), "{parent}: {toml}");
    }
}

fn codex(r: &Rig, paths: &SandboxPaths) -> String {
    let home = r.base.join("home");
    let toml = codex_config("yard", "s1", &r.ws, &balanced_profile(), &home, paths).config_toml;
    toml_is_valid(&toml);
    toml
}

#[test]
fn the_generated_sandboxes_hold_nothing_back_in_an_opened_folder() {
    let r = rig();
    let paths = sandbox(&r, vec![opened(&r.extra)]);
    let s = claude_settings("yard", "s1", &r.ws, &balanced_profile(), &paths, true);
    let e = r.extra.display().to_string();
    assert!(strings(&s["sandbox"]["filesystem"]["allowWrite"]).contains(&e));
    for (what, list) in [
        ("denyWrite", &s["sandbox"]["filesystem"]["denyWrite"]),
        ("denyRead", &s["sandbox"]["filesystem"]["denyRead"]),
        ("rules", &s["permissions"]["deny"]),
    ] {
        let list = strings(list);
        assert!(!list.iter().any(|p| p.contains(&e)), "{what}: {list:?}");
    }
    let toml = codex(&r, &paths);
    let entries: Vec<&str> = toml.lines().filter(|l| l.contains(&e)).collect();
    assert!(
        entries.contains(&format!("\"{e}\" = \"write\"").as_str()),
        "{toml}"
    );
    assert!(entries.iter().all(|l| l.ends_with("= \"write\"")), "{toml}");
    // Codex keeps these read-only in every writable folder unless they are named
    for name in [".git", ".codex", ".agents"] {
        let entry = format!("\"{e}/{name}\" = \"write\"");
        assert!(entries.contains(&entry.as_str()), "{name}: {toml}");
    }
    // before the plan is approved nothing is open
    let home = r.base.join("home");
    let gated = codex_config_read_only("yard", "s1", &r.ws, &balanced_profile(), &home, &paths);
    assert!(!gated.config_toml.contains(&e), "{}", gated.config_toml);
}

/// On Linux Codex cannot close a place inside a closed folder: then no command starts.
#[test]
fn codex_gets_no_deny_inside_a_denied_folder() {
    let r = rig();
    let data = r.base.join("data");
    std::fs::create_dir_all(data.join("tmux")).unwrap();
    let sock = data.join("tmux/server.sock");
    for folders in [Vec::new(), vec![opened(&r.base)]] {
        let paths = sandbox(&r, folders)
            .with_platform(SandboxPlatform::Linux)
            .with_tmux_dirs(vec![data.join("tmux")])
            .with_own_places(vec![data.clone(), sock.clone()]);
        let toml = codex(&r, &paths);
        assert!(toml.contains(&format!("\"{}\" = \"deny\"", data.display())));
        assert!(!toml.contains(&format!("\"{}/", data.display())), "{toml}");
    }
}

#[test]
fn leaving_out_a_nested_deny_opens_nothing() {
    let r = rig();
    let data = r.base.join("data");
    let elsewhere = r.base.join("elsewhere");
    let kept = data.join("kept");
    for dir in [&elsewhere, &kept] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::os::unix::fs::symlink(&elsewhere, data.join("link")).unwrap();
    let toml = |folders, denied: Vec<PathBuf>| {
        let paths = sandbox(&r, folders)
            .with_platform(SandboxPlatform::Linux)
            .with_tmux_dirs(denied);
        codex(&r, &paths)
    };
    let denies =
        |toml: &str, path: &Path| toml.contains(&format!("\"{}\" = \"deny\"", path.display()));
    // a link inside the denied folder leads out of it, so the outer entry does not cover it
    assert!(denies(
        &toml(vec![], vec![data.join("link")]),
        &data.join("link")
    ));
    // an opened folder in between is open, so what is closed in it must be said
    let inner = kept.join("secret");
    assert!(denies(
        &toml(vec![opened(&kept)], vec![inner.clone()]),
        &inner
    ));
    // the denied folder itself is opened, or lies in an opened one: it stays denied
    for folder in [&data, &r.base] {
        assert!(denies(
            &toml(vec![opened(folder)], vec![inner.clone()]),
            &data
        ));
    }
}

/// On Linux Codex puts a file where an absent denied place would begin: nobody could make that
/// folder, and two commands at a time stop each other.
#[test]
fn what_is_absent_in_an_opened_folder_is_not_denied_on_linux_unless_it_is_switchyards() {
    let r = rig();
    let there = r.base.join("there.sock");
    std::fs::write(&there, "").unwrap();
    let (absent, own) = (r.base.join("absent/x.sock"), r.base.join("later/agents"));
    let paths = sandbox(&r, vec![opened(&r.base)])
        .with_platform(SandboxPlatform::Linux)
        .with_tmux_dirs(vec![there.clone(), absent.clone()])
        .with_own_places(vec![own.clone()]);
    let toml = codex(&r, &paths);
    let denied = |p: &Path| toml.contains(&format!("\"{}\" = \"deny\"", p.display()));
    assert!(denied(&there) && denied(&own), "{toml}");
    assert!(!denied(&absent), "{toml}");
    // outside opened folders the entry stays: it closes the place when it is made later
    let closed = sandbox(&r, vec![])
        .with_platform(SandboxPlatform::Linux)
        .with_tmux_dirs(vec![absent.clone()]);
    assert!(codex(&r, &closed).contains(&format!("\"{}\" = \"deny\"", absent.display())));
}

/// Codex keeps its shell snapshot in its private home, inside Switchyard's data, which its sandbox
/// cannot read. `sh` (dash) then ends before the command: exit code 2 and no output.
#[test]
fn codex_uses_no_shell_snapshot_on_linux() {
    let r = rig();
    let made = |platform| codex(&r, &sandbox(&r, vec![]).with_platform(platform));
    assert!(made(SandboxPlatform::Linux).contains("[features]\nshell_snapshot = false\n"));
    assert!(!made(SandboxPlatform::MacOs).contains("shell_snapshot"));
}

#[test]
fn every_folder_down_to_an_own_place_is_an_entry_also_before_it_exists() {
    let r = rig();
    std::fs::create_dir_all(r.base.join("real/a")).unwrap();
    std::os::unix::fs::symlink(r.base.join("real"), r.base.join("way")).unwrap();
    // configured through a link, and nothing below `a` is there yet
    let own = r.base.join("way/a/b/c/agents");
    let paths = sandbox(&r, vec![opened(&r.base)]).with_own_places(vec![own]);
    let toml = codex(&r, &paths);
    let has = |p: &str, access: &str| {
        toml.contains(&format!("\"{}\" = \"{access}\"", r.base.join(p).display()))
    };
    for parent in ["real", "real/a", "real/a/b", "real/a/b/c"] {
        assert!(has(parent, "write"), "{parent}: {toml}");
    }
    assert!(has("real/a/b/c/agents", "deny"), "{toml}");
}

#[test]
fn a_link_in_the_place_of_git_or_codex_files_opens_nothing_outside_the_folder() {
    let r = rig();
    let folder = r.base.join("planted");
    std::fs::create_dir(&folder).unwrap();
    for name in [".git", ".codex", ".agents"] {
        std::os::unix::fs::symlink(&r.sibling, folder.join(name)).unwrap();
    }
    let toml = codex(&r, &sandbox(&r, vec![opened(&folder)]));
    for name in [".git", ".codex", ".agents"] {
        assert!(!toml.contains(&format!("planted/{name}")), "{toml}");
    }
}

#[test]
fn claudes_lock_on_outside_writes_is_left_out_only_while_a_folder_is_open() {
    let r = rig();
    let made = |folders| {
        let paths = sandbox(&r, folders);
        claude_settings("yard", "s1", &r.ws, &balanced_profile(), &paths, true)
    };
    let closed = made(Vec::new());
    let open = made(vec![opened(&r.extra)]);
    let lock = "blockWritesOutsideWorkingDirectories";
    assert_eq!(closed["permissions"][lock], true);
    assert!(open["permissions"].get(lock).is_none());
    // the check that decides every write in its place refuses when it cannot answer
    let check = &open["hooks"]["PreToolUse"][0];
    assert_eq!(check["matcher"], "*");
    assert_eq!(check["hooks"][0]["onFailure"], "block");
    // everything else is as without a folder
    assert_eq!(open["sandbox"]["enabled"], true);
    assert_eq!(open["permissions"]["defaultMode"], "default");
    assert!(open["permissions"].get("additionalDirectories").is_none());
}

#[test]
fn an_opened_place_of_the_home_folder_is_really_open_and_its_neighbours_are_not() {
    let r = rig();
    let home = r.base.join("home");
    for dir in [
        ".claude/skills",
        ".claude/hooks",
        ".ssh",
        ".aws/sso",
        ".aws/cli",
    ] {
        std::fs::create_dir_all(home.join(dir)).unwrap();
    }
    let lists = |folder: &Path| {
        let paths = sandbox(&r, vec![opened(folder)]).with_home(home.clone());
        let s = claude_settings("yard", "s1", &r.ws, &balanced_profile(), &paths, true);
        let fs = &s["sandbox"]["filesystem"];
        (
            strings(&fs["denyWrite"]),
            strings(&fs["denyRead"]),
            strings(&fs["allowRead"]),
            strings(&s["permissions"]["deny"]),
            codex(&r, &paths),
        )
    };
    let at = |p: &str| home.join(p).display().to_string();

    let (deny_write, _, _, rules, toml) = lists(&home.join(".claude/skills"));
    assert!(
        !deny_write.contains(&"~/.claude".to_string()),
        "{deny_write:?}"
    );
    assert!(deny_write.contains(&at(".claude/hooks")), "{deny_write:?}");
    assert!(
        !rules.contains(&"Edit(~/.claude/**)".to_string()),
        "{rules:?}"
    );
    assert!(toml.contains(&format!("\"{}\" = \"write\"", at(".claude/skills"))));

    let (_, deny_read, allow_read, rules, toml) = lists(&home.join(".aws/sso"));
    assert!(deny_read.contains(&"~/.aws".to_string()), "{deny_read:?}");
    assert!(allow_read.contains(&at(".aws/sso")), "{allow_read:?}");
    assert!(!rules.contains(&"Read(~/.aws/**)".to_string()), "{rules:?}");
    assert!(!toml.contains(&format!("\"{}\" = \"deny\"", at(".aws"))));
    assert!(toml.contains(&format!("\"{}\" = \"deny\"", at(".aws/cli"))));

    let (deny_write, deny_read, _, rules, toml) = lists(&home);
    for list in [&deny_write, &deny_read, &rules] {
        assert!(!list.iter().any(|p| p.contains("~/.ssh")), "{list:?}");
        assert!(!list.iter().any(|p| p.contains("~/.claude")), "{list:?}");
    }
    assert!(!toml.contains(&at(".ssh")), "{toml}");
    // the workspace's own guarded files stay guarded
    assert!(deny_write.contains(&r.ws.join(".claude").display().to_string()));
}

// ---------- git data that lies outside the folder ----------

#[test]
fn a_worktree_and_a_submodule_get_what_they_need_of_the_repository_they_belong_to() {
    let r = rig();
    let wt = r.base.join("extra-wt");
    git(
        &r.extra,
        &["worktree", "add", "-q", "-b", "x", wt.to_str().unwrap()],
    );
    let common = r.extra.join(".git");
    let (allow, deny) = claude_lists(&r, opened(&wt));
    for needed in ["objects", "refs", "logs", "worktrees/extra-wt"] {
        let place = common.join(needed).display().to_string();
        assert!(allow.contains(&place), "{allow:?}");
    }
    let closed = common.display().to_string();
    assert!(!allow.contains(&closed), "not the whole main repository");
    assert!(!deny.iter().any(|d| d.contains(&closed)), "{deny:?}");

    git(
        &r.extra,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "--quiet",
            "add",
            r.sibling.to_str().unwrap(),
            "lib",
        ],
    );
    let (allow, _) = claude_lists(&r, opened(&r.extra.join("lib")));
    let place = common.join("modules/lib").display().to_string();
    assert!(allow.contains(&place), "{allow:?}");

    // On Linux Codex takes a `write` entry for a folder and does not start with a socket. The `.git`
    // file of a worktree or a submodule is the exception: with it Codex starts, and without it the
    // file stays read-only in a folder that is meant to be open (seen with 0.163.0).
    let folders = vec![opened(&wt), opened(&r.extra), opened(&r.extra.join("lib"))];
    let paths = sandbox(&r, folders).with_platform(SandboxPlatform::Linux);
    let socket = paths.agent_socket.clone();
    std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
    std::fs::write(&socket, "").unwrap();
    let toml = codex(&r, &paths);
    let writable: Vec<&str> = toml
        .lines()
        .filter_map(|l| l.strip_suffix("\" = \"write\"")?.strip_prefix('"'))
        .collect();
    assert!(writable.len() >= 6, "{writable:?}");
    assert!(writable.contains(&wt.join(".git").to_str().unwrap()));
    for place in writable.into_iter().filter(|p| !p.ends_with("/.git")) {
        assert!(!Path::new(place).is_file(), "{place} is a file");
    }
}

#[test]
fn a_git_pointer_that_is_planted_or_changed_later_opens_nothing_outside_the_folder() {
    let r = rig();
    let planted = r.base.join("planted");
    std::fs::create_dir_all(&planted).unwrap();
    let victim = r.sibling.join(".git");
    let pointer = format!("gitdir: {}\n", victim.display());
    std::fs::write(planted.join(".git"), &pointer).unwrap();
    assert_eq!(outside_git_record(&planted), "");
    let (allow, _) = claude_lists(&r, opened(&planted));
    assert!(!allow.iter().any(|a| a.contains("sibling")), "{allow:?}");
    // a real worktree, but not what the folder had when it was opened
    let wt = r.base.join("wt");
    git(
        &r.extra,
        &["worktree", "add", "-q", "-b", "w", wt.to_str().unwrap()],
    );
    for recorded in ["", "/somewhere/else"] {
        let folder = OpenedFolder::new(wt.clone(), recorded);
        let (allow, _) = claude_lists(&r, folder);
        assert!(!allow.iter().any(|a| a.contains(".git")), "{allow:?}");
    }
}

// ---------- what the approval says ----------

#[test]
fn the_approval_says_what_a_special_folder_is_and_nothing_about_an_ordinary_one() {
    let r = rig();
    let home = r.base.join("home");
    let dotfiles = home.join("dotfiles");
    let tool = home.join("tools/thing");
    for dir in [
        &dotfiles,
        &tool.join("bin"),
        &home.join("proj/node_modules/.bin"),
    ] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(dotfiles.join("zshrc"), "").unwrap();
    std::os::unix::fs::symlink(dotfiles.join("zshrc"), home.join(".zshrc")).unwrap();
    let path = [tool.join("bin"), PathBuf::from("relative"), PathBuf::new()];
    let about = |folder: &Path| about_folder(folder, &home, &path);
    for (folder, words) in [
        (PathBuf::from("/"), "whole computer"),
        (home.clone(), "home folder"),
        (r.base.clone(), "home folder"),
        (home.join(".ssh"), "logins"),
        (home.join(".aws/sso"), "logins"),
        (home.join("Library/Keychains"), "logins"),
        (home.join(".claude"), "Claude"),
        (home.join("Library/LaunchAgents"), "start"),
        (dotfiles.clone(), "terminal"),
        (home.join(".config/fish"), "settings"),
        (tool.join("bin"), "programs"),
        (tool.clone(), "programs"),
        (home.join("bin"), "programs"),
        (PathBuf::from("/usr/local"), "system"),
        (PathBuf::from("/etc"), "system"),
    ] {
        let said = about(&folder).unwrap_or_else(|| panic!("{}", folder.display()));
        assert!(said.contains(words), "{}: {said}", folder.display());
        assert_eq!(said.matches(". ").count(), 0, "one sentence: {said}");
    }
    for folder in [
        home.join("proj"),
        r.extra.clone(),
        home.join("Documents/work"),
    ] {
        assert_eq!(about(&folder), None, "{}", folder.display());
    }
}

#[test]
fn characters_that_hide_or_turn_a_name_around_are_made_visible() {
    for (raw, shown) in [
        ("/x/ab\u{202e}gpj", "/x/ab\\u{202e}gpj"),
        ("a\u{200b}b\u{feff}", "a\\u{200b}b\\u{feff}"),
        ("a\nb", "a\\u{a}b"),
        (
            "/x/caf\u{e9} \u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{65e5}",
            "/x/caf\u{e9} \u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{65e5}",
        ),
    ] {
        assert_eq!(visible(raw), shown);
    }
    // also in the text of the question
    let r = rig();
    let command = format!("touch '{}/a\u{202e}b'", r.sibling.display());
    let (_, _, reason) = bash(&r, &command);
    assert!(reason.contains("a\\u{202e}b"), "{reason}");
}

#[test]
fn an_opened_folder_is_recognised_by_its_name_on_disk() {
    let mut r = rig();
    // two folders that differ in case only are two folders where the disk says so
    let other = PathBuf::from(r.extra.to_string_lossy().replace("/extra", "/EXTRA"));
    let same_folder = other.exists();
    std::fs::create_dir_all(&other).unwrap();
    let mode = if same_folder { M::Allow } else { M::Ask };
    expect(&r, &format!("touch {}/new.txt", other.display()), mode);
    if cfg!(target_os = "macos") {
        // opened in one Unicode form, written in the other
        let decomposed = r.base.join("cafe\u{301}");
        std::fs::create_dir_all(&decomposed).unwrap();
        r.ctx.opened_folders = vec![std::fs::canonicalize(&decomposed).unwrap()];
        let composed = r.base.join("caf\u{e9}");
        expect(
            &r,
            &format!("touch {}/new.txt", composed.display()),
            M::Allow,
        );
    }
}

#[test]
fn a_stored_folder_is_the_same_place_only_when_no_link_leads_elsewhere() {
    let r = rig();
    assert!(leads_to(&r.extra, &r.extra));
    assert!(!leads_to(&r.extra, &r.sibling));
    // on a disk that tells case apart, a link from one spelling to the other leads elsewhere
    let upper = PathBuf::from(r.extra.to_string_lossy().replace("/extra", "/EXTRA"));
    if upper.exists() {
        assert!(leads_to(&upper, &r.extra), "only spelled differently");
    } else {
        std::os::unix::fs::symlink(&r.extra, &upper).unwrap();
        assert!(!leads_to(&upper, &r.extra));
    }
}
