//! More than one folder per session (docs/workspaces.md, Part 2): what the hook does in a folder
//! the owner opened, what the generated sandboxes contain, and which folders are never openable.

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
        permission_request: false,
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

fn limits(r: &Rig) -> FolderLimits {
    FolderLimits {
        home: r.base.join("home"),
        workspace: r.ws.clone(),
        protected: vec![
            (r.base.join("data"), "Switchyard's own data".into()),
            (
                r.base.join("others/ws2"),
                "another session's workspace".into(),
            ),
        ],
        workspace_common_dir: None,
    }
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
        once: false,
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
fn what_protects_the_workspace_protects_an_opened_repository() {
    let r = rig();
    let e = r.extra.display();
    for (what, command, mode) in [
        (
            "claude settings",
            format!("echo '{{}}' > {e}/.claude/settings.json"),
            M::Block,
        ),
        (
            "claude hooks",
            format!("touch {e}/.claude/hooks/x.sh"),
            M::Block,
        ),
        (
            "claude skills",
            format!("touch {e}/sub/.claude/skills/x/SKILL.md"),
            M::Block,
        ),
        (
            "codex config",
            format!("touch {e}/.codex/config.toml"),
            M::Block,
        ),
        (
            "mcp servers",
            format!("echo '{{}}' > {e}/.mcp.json"),
            M::Block,
        ),
        (
            "nested mcp servers",
            format!("echo '{{}}' > {e}/pkg/.mcp.json"),
            M::Block,
        ),
        (
            "git hooks",
            format!("touch {e}/.git/hooks/pre-commit"),
            M::Ask,
        ),
        ("git config", format!("echo x >> {e}/.git/config"), M::Ask),
        (
            "another spelling of case",
            format!("touch {e}/.CLAUDE/settings.json"),
            M::Block,
        ),
    ] {
        let (got, _, reason) = bash(&r, &command);
        assert_eq!(got, mode, "{what}: `{command}` ({reason})");
    }
    // an ordinary file next to them is fine
    expect(&r, &format!("touch {e}/src/main.rs"), M::Allow);
}

#[test]
fn a_file_tool_is_decided_in_an_opened_folder_as_in_the_workspace() {
    let r = rig();
    let tool = |name: &str, path: &Path| {
        evaluate(
            &check(name, json!({"file_path": path, "content": "x"}), &r.ws),
            &r.ctx,
            &BTreeMap::new(),
            &[],
        )
    };
    for name in ["Write", "Edit", "MultiEdit", "NotebookEdit"] {
        let v = tool(name, &r.extra.join("src/a.txt"));
        assert_eq!(v.mode, M::Allow, "{name}: {}", v.reason);
    }
    // guarded files stay guarded, .git internals still ask
    for guarded in [".claude/settings.json", ".codex/config.toml", ".mcp.json"] {
        let v = tool("Write", &r.extra.join(guarded));
        assert_eq!(v.mode, M::Block, "{guarded}: {}", v.reason);
    }
    let v = tool("Write", &r.extra.join(".git/config"));
    assert_eq!(v.mode, M::Ask, "{}", v.reason);
    // a sibling folder that was not opened is a question of its own
    let v = tool("Write", &r.sibling.join("a.txt"));
    assert_eq!(v.mode, M::Ask, "{}", v.reason);
    // a patch applied by Codex is a sandboxed write like a shell command
    let target = r.extra.join("a.txt");
    let patch = format!(
        "*** Begin Patch\n*** Add File: {}\n+x\n*** End Patch",
        target.display()
    );
    let v = evaluate(
        &check("apply_patch", json!({ "input": patch }), &r.ws),
        &r.ctx,
        &BTreeMap::new(),
        &[],
    );
    assert_eq!(v.mode, M::Allow, "{}", v.reason);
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

// ---------- never openable ----------

#[test]
fn places_that_are_never_openable_are_refused() {
    let r = rig();
    let l = limits(&r);
    let home = l.home.clone();
    for folder in [
        PathBuf::from("/"),
        home.clone(),
        r.base.clone(),
        PathBuf::from("/etc"),
        PathBuf::from("/usr/local/lib"),
        PathBuf::from("/tmp"),
        PathBuf::from("/private/tmp"),
        PathBuf::from("/var/tmp"),
        home.join(".ssh"),
        home.join(".SSH"),
        home.join(".aws/sso"),
        home.join(".claude"),
        home.join(".codex/skills"),
        home.join(".config"),
        home.join("Library"),
        home.join("proj/.claude"),
        l.workspace.clone(),
        l.workspace.join("sub"),
        r.base.clone(),
        r.base.join("data"),
        r.base.join("data/sessions"),
        r.base.join("others/ws2"),
        r.base.join("others/ws2/deeper"),
        r.base.join("others"),
        // ".." written out and another case
        home.join("proj/../.ssh"),
        PathBuf::from(home.to_string_lossy().to_uppercase()).join(".ssh"),
        PathBuf::from("relative/folder"),
    ] {
        assert!(
            why_not_openable(&folder, &l).is_some(),
            "{} should be refused",
            folder.display()
        );
    }
    for folder in [r.extra.clone(), r.sibling.clone(), home.join("proj")] {
        assert_eq!(why_not_openable(&folder, &l), None, "{}", folder.display());
    }
}

#[test]
fn a_link_does_not_hide_a_place_that_is_never_openable() {
    let r = rig();
    let l = limits(&r);
    let secret = l.home.join(".ssh");
    std::fs::create_dir_all(&secret).unwrap();
    let alias = r.base.join("alias");
    std::os::unix::fs::symlink(&secret, &alias).unwrap();
    // given as written, the link; given as the caller resolves it, the target: both refused
    assert!(why_not_openable(&alias, &l).is_some());
    assert!(why_not_openable(&std::fs::canonicalize(&alias).unwrap(), &l).is_some());
    // a link to another session's workspace
    std::fs::create_dir_all(r.base.join("others/ws2")).unwrap();
    let alias2 = r.base.join("alias2");
    std::os::unix::fs::symlink(r.base.join("others/ws2"), &alias2).unwrap();
    assert!(why_not_openable(&alias2, &l).is_some());
}

#[test]
fn another_checkout_of_the_sessions_own_repository_is_refused() {
    let r = rig();
    let main = r.base.join("main-checkout");
    repo(&main, "main");
    git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "other",
            r.base.join("wt").to_str().unwrap(),
        ],
    );
    let mut l = limits(&r);
    l.workspace = r.base.join("wt");
    l.workspace_common_dir = Some(main.join(".git"));
    assert!(why_not_openable(&main, &l).is_some(), "the main checkout");
    assert!(why_not_openable(&main.join("src"), &l).is_some());
    assert!(why_not_openable(&r.base, &l).is_some(), "holds both");
    assert_eq!(why_not_openable(&r.sibling, &l), None);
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

#[test]
fn claude_may_write_exactly_the_opened_folder_and_keeps_its_guarded_files() {
    let r = rig();
    let paths = sandbox(&r, vec![OpenedFolder::new(r.extra.clone(), None)]);
    let s = claude_settings("yard", "s1", &r.ws, &balanced_profile(), &paths, true);
    let allow = strings(&s["sandbox"]["filesystem"]["allowWrite"]);
    let deny = strings(&s["sandbox"]["filesystem"]["denyWrite"]);
    let e = r.extra.display().to_string();
    assert!(allow.contains(&e), "{allow:?}");
    assert!(!allow.iter().any(|a| a.contains("sibling")), "{allow:?}");
    for guarded in [
        ".claude",
        ".codex",
        ".mcp.json",
        ".git/hooks",
        ".git/config",
    ] {
        assert!(
            deny.contains(&format!("{e}/{guarded}")),
            "{guarded} in {deny:?}"
        );
    }
    let rules = strings(&s["permissions"]["deny"]);
    assert!(
        rules.contains(&format!("Edit(/{e}/.claude/**)")),
        "{rules:?}"
    );
    // nothing is opened without the owner's say
    let none = claude_settings(
        "yard",
        "s1",
        &r.ws,
        &balanced_profile(),
        &sandbox(&r, vec![]),
        true,
    );
    assert!(!strings(&none["sandbox"]["filesystem"]["allowWrite"]).contains(&e));
}

#[test]
fn an_opened_worktree_commits_into_its_main_repository_but_cannot_change_its_hooks() {
    let r = rig();
    let wt = r.base.join("extra-wt");
    git(
        &r.extra,
        &["worktree", "add", "-q", "-b", "x", wt.to_str().unwrap()],
    );
    let folder = OpenedFolder::new(wt.clone(), None);
    let common = r.extra.join(".git").canonicalize().unwrap();
    assert_eq!(
        folder.git.as_ref().map(|g| g.common_dir.as_path()),
        Some(common.as_path())
    );
    let s = claude_settings(
        "yard",
        "s1",
        &r.ws,
        &balanced_profile(),
        &sandbox(&r, vec![folder]),
        true,
    );
    let allow = strings(&s["sandbox"]["filesystem"]["allowWrite"]);
    let deny = strings(&s["sandbox"]["filesystem"]["denyWrite"]);
    for needed in ["objects", "refs", "logs", "worktrees/extra-wt"] {
        assert!(
            allow.contains(&format!("{}/{needed}", common.display())),
            "{allow:?}"
        );
    }
    // only this worktree's own directory, not the other worktrees' (nor the pointer files)
    assert!(!allow.contains(&format!("{}/worktrees", common.display())));
    for guarded in ["hooks", "config", "modules", "worktrees/extra-wt/commondir"] {
        assert!(
            deny.contains(&format!("{}/{guarded}", common.display())),
            "{deny:?}"
        );
    }
    assert!(
        deny.contains(&format!("{}/.git", wt.display())),
        "the pointer file: {deny:?}"
    );
}

#[test]
fn codex_gets_the_folder_as_writable_only_once_the_plan_is_approved() {
    let r = rig();
    let paths = sandbox(&r, vec![OpenedFolder::new(r.extra.clone(), None)]);
    let home = r.base.join("home");
    let normal = codex_config("yard", "s1", &r.ws, &balanced_profile(), &home, &paths);
    let e = r.extra.display();
    assert!(
        normal.config_toml.contains(&format!("\"{e}\" = \"write\"")),
        "{}",
        normal.config_toml
    );
    for guarded in [".claude", ".mcp.json", ".git/hooks", ".git/config"] {
        assert!(
            normal
                .config_toml
                .contains(&format!("\"{e}/{guarded}\" = \"read\"")),
            "{guarded}"
        );
    }
    assert!(normal
        .config_toml
        .contains(&format!("\"{e}/.codex\" = \"deny\"")));
    let table = normal
        .config_toml
        .find("[permissions.switchyard.filesystem.\":workspace_roots\"]")
        .unwrap();
    assert!(
        normal
            .config_toml
            .find(&format!("\"{e}\" = \"write\""))
            .unwrap()
            < table
    );
    toml_is_valid(&normal.config_toml);
    let gated = codex_config_read_only("yard", "s1", &r.ws, &balanced_profile(), &home, &paths);
    assert!(
        !gated.config_toml.contains(&format!("\"{e}\"")),
        "{}",
        gated.config_toml
    );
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
    let paths = sandbox(
        &r,
        vec![OpenedFolder::new(wt1, None), OpenedFolder::new(wt2, None)],
    );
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
fn a_planted_git_pointer_opens_nothing_outside_the_folder() {
    let r = rig();
    let planted = r.base.join("planted");
    std::fs::create_dir_all(&planted).unwrap();
    let victim = r.sibling.join(".git");
    std::fs::write(
        planted.join(".git"),
        format!("gitdir: {}\n", victim.display()),
    )
    .unwrap();
    let folder = OpenedFolder::new(planted.clone(), None);
    assert!(folder.git.is_none());
    let (allow, deny) = claude_lists(&r, folder);
    assert!(!allow.iter().any(|a| a.contains("sibling")), "{allow:?}");
    assert!(deny.contains(&planted.join(".git").display().to_string()));
}

#[test]
fn a_subfolder_of_a_repository_does_not_open_the_repository_around_it() {
    let r = rig();
    let sub = r.extra.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let folder = OpenedFolder::new(sub.clone(), None);
    assert!(folder.git.is_none());
    let (allow, deny) = claude_lists(&r, folder);
    assert!(!allow.iter().any(|a| a.contains(".git")), "{allow:?}");
    assert!(deny.contains(&sub.join(".git").display().to_string()));
}

#[test]
fn a_folder_without_git_cannot_get_one_made_in_it() {
    let r = rig();
    let plain = r.base.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let (_, deny) = claude_lists(&r, OpenedFolder::new(plain.clone(), None));
    assert!(
        deny.contains(&plain.join(".git").display().to_string()),
        "{deny:?}"
    );
}

#[test]
fn a_repository_that_changed_since_the_folder_was_opened_is_not_opened() {
    let r = rig();
    let wt = r.base.join("wt-rec");
    git(
        &r.extra,
        &["worktree", "add", "-q", "-b", "rec", wt.to_str().unwrap()],
    );
    let same = r.extra.join(".git").canonicalize().unwrap();
    let kept = OpenedFolder::new(wt.clone(), Some(&same.to_string_lossy()));
    assert!(kept.git.is_some());
    let changed = OpenedFolder::new(wt.clone(), Some("/somewhere/else/.git"));
    assert!(changed.git.is_none());
    let was_none = OpenedFolder::new(wt, Some(""));
    assert!(was_none.git.is_none());
}

// ---------- review round: what a folder holds, hidden places, spelling ----------

#[test]
fn a_folder_that_runs_code_at_login_or_from_the_path_is_never_openable() {
    let r = rig();
    let l = limits(&r);
    for place in [
        "Library/LaunchAgents",
        "Library/Application Support/Foo",
        ".config/fish",
        ".config/some-tool/nested",
        ".local/bin",
        ".local/share/x",
        "bin",
        ".cargo/bin",
        ".oh-my-zsh/custom",
        ".vscode/extensions",
        ".dotfiles",
        ".some-new-tool/data",
        "go/bin",
        "Applications/Thing.app",
    ] {
        let folder = l.home.join(place);
        assert!(
            why_not_openable(&folder, &l).is_some(),
            "~/{place} should be refused"
        );
    }
    // ordinary places stay possible, also next to a hidden folder
    for place in [
        "proj",
        "src/app",
        "go/src/app",
        "Documents/work",
        "dotfiles",
    ] {
        let folder = l.home.join(place);
        assert_eq!(why_not_openable(&folder, &l), None, "~/{place}");
    }
}

#[test]
fn a_plain_folder_with_repositories_below_it_is_not_openable() {
    let r = rig();
    let projects = r.base.join("projects");
    repo(&projects.join("a"), "main");
    std::fs::create_dir_all(projects.join("brand-new")).unwrap();
    assert!(holds_repository(&projects).is_some());
    // also deeper down
    let deep = r.base.join("deep");
    repo(&deep.join("x/y/z"), "main");
    assert!(holds_repository(&deep).is_some());
    // a folder with none
    let plain = r.base.join("plain");
    std::fs::create_dir_all(plain.join("a/b")).unwrap();
    std::fs::write(plain.join("a/f.txt"), "x").unwrap();
    assert_eq!(holds_repository(&plain), None);
}

#[test]
fn a_search_that_hits_its_limit_or_cannot_read_something_says_no() {
    let r = rig();
    // too many folders to look through
    let wide = r.base.join("wide");
    for i in 0..2100 {
        std::fs::create_dir_all(wide.join(format!("d{i}"))).unwrap();
    }
    assert!(holds_repository(&wide).is_some(), "limit hit means no");
    // a folder that cannot be read
    use std::os::unix::fs::PermissionsExt;
    let closed = r.base.join("closed");
    std::fs::create_dir_all(closed.join("locked")).unwrap();
    std::fs::set_permissions(
        closed.join("locked"),
        std::fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    let verdict = holds_repository(&closed);
    std::fs::set_permissions(
        closed.join("locked"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    // (running as root can read anything: then there is nothing unreadable)
    if std::fs::read_dir(closed.join("locked")).is_err() {
        assert!(verdict.is_some(), "unreadable means no");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_protected_place_is_compared_by_the_name_on_disk_unicode_included() {
    let r = rig();
    let mut l = limits(&r);
    // stored decomposed (what the disk keeps), asked about composed, and the other way round
    let decomposed = r.base.join("cafe\u{301}-data");
    std::fs::create_dir_all(decomposed.join("inner")).unwrap();
    let composed = r.base.join("caf\u{e9}-data");
    l.protected = vec![(composed.clone(), "protected".into())];
    assert!(why_not_openable(&decomposed.join("inner"), &l).is_some());
    l.protected = vec![(decomposed.clone(), "protected".into())];
    assert!(why_not_openable(&composed.join("inner"), &l).is_some());
    // the home folder
    let home = r.base.join("h\u{f6}me");
    std::fs::create_dir_all(r.base.join("ho\u{308}me/proj")).unwrap();
    l.home = home;
    assert!(why_not_openable(&r.base.join("ho\u{308}me"), &l).is_some());
}

// ---------- commands that destroy work in an opened folder ----------

fn ask_always_item(r: &Rig, command: &str) -> Option<Classified> {
    classify(&check("Bash", json!({ "command": command }), &r.ws), &r.ctx)
        .into_iter()
        .find(|i| i.floor == Floor::AskAlways)
}

#[test]
fn work_destroying_commands_in_an_opened_folder_ask_every_time() {
    let r = rig();
    std::fs::create_dir_all(r.extra.join("src")).unwrap();
    let e = r.extra.display();
    for command in [
        format!("rm -rf {e}"),
        format!("rm -r {e}/"),
        format!("rm -rf {e}/*"),
        format!("rm -rf {e}/src"),
        format!("rm -fr {e}/.git"),
        format!("cd {e} && rm -rf ."),
        format!("cd {e} && rm -rf ./*"),
        format!("git -C {e} reset --hard"),
        format!("git -C {e} reset --hard HEAD~1"),
        format!("cd {e} && git reset --hard"),
        format!("cd {e} && git checkout -- ."),
        format!("cd {e} && git checkout ."),
        format!("cd {e} && git checkout -f main"),
        format!("cd {e} && git checkout main -- src/a.rs"),
        format!("cd {e} && git restore src/a.rs"),
        format!("cd {e} && git restore --worktree ."),
        format!("cd {e} && git switch --discard-changes main"),
        format!("cd {e} && git clean -fd"),
        format!("cd {e} && git clean -xdf"),
        format!("cd {e} && git branch -D old"),
        format!("cd {e} && git branch -d -f old"),
        format!("cd {e} && git stash drop"),
        format!("cd {e} && git stash clear"),
        format!("cd {e} && git update-ref -d refs/heads/main"),
        format!("cd {e} && git checkout src"),
        format!("cd {e} && git checkout -fq main"),
        format!("cd {e} && git clean -df"),
        format!("cd {e} && git clean -xfd"),
        format!("cd {e} && git rm -rf ."),
        format!("cd {e} && git reset --keep HEAD~1"),
        format!("cd {e} && git gc --prune=now"),
        format!("cd {e} && find . -delete"),
        format!("find {e} -exec rm -rf {{}} +"),
        format!("rm -rf {e}/src/*"),
        format!("rm -f {e}/*"),
        format!("cd {e} && rm -f *"),
        format!("cd {e} && rm -r -f src"),
        format!("cd {e} && gh pr checkout 5 --force"),
        format!("cd {e} && git reflog expire --expire=now --all"),
    ] {
        let item = ask_always_item(&r, &command)
            .unwrap_or_else(|| panic!("`{command}` should ask every time"));
        let v = evaluate(
            &check("Bash", json!({ "command": command }), &r.ws),
            &r.ctx,
            &BTreeMap::new(),
            &[],
        );
        assert_eq!(v.mode, M::Ask, "`{command}`");
        // a decision for the session or for good does not lift it ...
        for detail in [None, Some(item.detail.clone())] {
            let g = [Grant {
                capability: item.capability,
                detail,
                once: false,
            }];
            let v = evaluate(
                &check("Bash", json!({ "command": command }), &r.ws),
                &r.ctx,
                &BTreeMap::new(),
                &g,
            );
            assert_eq!(v.mode, M::Ask, "`{command}` with a standing grant");
        }
        // ... a grant that one call uses up does (git's own internals ask for their own reason)
        if command.ends_with("/.git") {
            continue;
        }
        let once = [Grant {
            capability: item.capability,
            detail: Some(item.detail.clone()),
            once: true,
        }];
        let v = evaluate(
            &check("Bash", json!({ "command": command }), &r.ws),
            &r.ctx,
            &BTreeMap::new(),
            &once,
        );
        assert_eq!(v.mode, M::Allow, "`{command}` armed once: {}", v.reason);
    }
}

#[test]
fn ordinary_work_in_an_opened_folder_is_not_asked_about() {
    let r = rig();
    let e = r.extra.display();
    for command in [
        format!("rm {e}/a.txt"),
        format!("rm -r {e}/src/old"),
        format!("rm -rf {e}/src/deep/er"),
        format!("rm -rf {e}/target/../target/debug"),
        format!("cd {e} && git status"),
        format!("cd {e} && git checkout -b feature"),
        format!("cd {e} && git switch main"),
        format!("cd {e} && git restore --staged a.txt"),
        format!("cd {e} && git branch -d merged"),
        format!("cd {e} && git stash"),
        format!("cd {e} && git commit -m x"),
        format!("cd {e} && git add -A"),
        format!("cd {e} && git clean -n"),
        format!("cd {e} && git clean -nd"),
        format!("cd {e} && git clean -dn"),
        format!("cd {e} && find target -name x"),
        format!("rm -f {e}/a.txt"),
        format!("rm -rf {e}/src/deep/*"),
        format!("cd {e} && git reset HEAD a.txt"),
        format!("cd {e} && git reset --soft HEAD~1"),
    ] {
        assert!(
            ask_always_item(&r, &command).is_none(),
            "`{command}` must not ask every time"
        );
    }
}

#[test]
fn the_sessions_own_workspace_is_judged_as_before() {
    let r = rig();
    let w = r.ws.display();
    for command in [
        format!("cd {w} && git reset --hard"),
        format!("git -C {w} branch -D old"),
        format!("rm -rf {w}/src"),
        "git rebase main".to_string(),
        "git commit --amend --no-edit".to_string(),
    ] {
        assert!(
            ask_always_item(&r, &command).is_none(),
            "`{command}` in the workspace is not an every-time question"
        );
    }
    let mut closed = rig();
    closed.ctx.opened_folders.clear();
    let e = closed.extra.display();
    assert!(ask_always_item(&closed, &format!("cd {e} && git reset --hard")).is_none());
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

#[cfg(target_os = "macos")]
#[test]
fn an_opened_folder_is_recognised_by_its_name_on_disk_whatever_the_spelling() {
    let r = rig();
    let upper = r.extra.to_string_lossy().replace("/extra", "/EXTRA");
    expect(&r, &format!("touch {upper}/new.txt"), M::Allow);
    // guarded files stay guarded under the other spelling
    let (mode, _, reason) = bash(&r, &format!("touch {upper}/.mcp.json"));
    assert_eq!(mode, M::Block, "{reason}");
    // a folder whose name has accents, opened in one Unicode form and written in the other
    let mut r = rig();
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

#[test]
fn history_that_the_reflog_brings_back_is_an_ordinary_question() {
    let r = rig();
    let e = r.extra.display();
    for command in [
        format!("cd {e} && git commit --amend --no-edit"),
        format!("cd {e} && git rebase main"),
        format!("cd {e} && git rebase --continue"),
        format!("cd {e} && git pull --rebase"),
    ] {
        assert!(ask_always_item(&r, &command).is_none(), "`{command}`");
        let (mode, _, reason) = bash(&r, &command);
        assert_eq!(mode, M::Ask, "`{command}`: {reason}");
        // a decision for the session covers the same call
        let item = classify(&check("Bash", json!({ "command": command }), &r.ws), &r.ctx)
            .into_iter()
            .find(|i| i.detail.contains("opened folder"))
            .unwrap_or_else(|| panic!("`{command}`"));
        let g = [Grant {
            capability: item.capability,
            detail: Some(item.detail.clone()),
            once: false,
        }];
        let v = evaluate(
            &check("Bash", json!({ "command": command }), &r.ws),
            &r.ctx,
            &BTreeMap::new(),
            &g,
        );
        assert_eq!(v.mode, M::Allow, "`{command}` with a session decision");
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
        switchyard_policies::writes_only_in_opened(&check(tool, input, &r.ws), &r.ctx, &[])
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
    // Switchyard's own places stay out, also inside an opened folder
    let own = [r.extra.join("data")];
    let call = |path: PathBuf| check("Write", json!({"file_path": path}), &r.ws);
    let judged = |path| switchyard_policies::writes_only_in_opened(&call(path), &r.ctx, &own);
    assert!(!judged(r.extra.join("data/switchyard.db")));
    assert!(judged(r.extra.join("other.txt")));
}
