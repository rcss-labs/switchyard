//! Owner-made links inside `~/.claude` and `~/.codex` (a dotfiles repository): the sandbox and the
//! hook guardrail see real paths, so the targets of the links must be protected as well.

use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
mod common;
use common::{codex_config, codex_config_read_only};
use switchyard_policies::*;
use switchyard_proto::model::{Capability as C, RuleMode as M};
use switchyard_proto::rpc::HookCheck;

struct Home {
    _dir: tempfile::TempDir,
    home: PathBuf,
    repo: PathBuf,
}

fn home() -> Home {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let home = base.join("home");
    let repo = base.join("dotfiles");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&repo).unwrap();
    Home {
        _dir: dir,
        home,
        repo,
    }
}

fn mkdir(p: &Path) {
    std::fs::create_dir_all(p).unwrap();
}
fn touch(p: &Path) {
    mkdir(p.parent().unwrap());
    std::fs::write(p, "x").unwrap();
}

#[test]
fn a_linked_tool_directory_is_protected_by_its_real_path_only() {
    let h = home();
    touch(&h.repo.join("claude/settings.json"));
    touch(&h.repo.join("README.md"));
    symlink(h.repo.join("claude"), h.home.join(".claude")).unwrap();
    let targets = protected_link_targets(&h.home);
    assert!(targets.contains(&h.repo.join("claude")), "{targets:?}");
    // the rest of the repository is the owner's to let an agent edit
    assert!(!targets.contains(&h.repo));
    assert!(!targets.iter().any(|t| *t == h.repo.join("README.md")));
}

#[test]
fn a_linked_single_file_and_links_one_level_inside_agents_and_commands_count() {
    let h = home();
    mkdir(&h.home.join(".claude/agents"));
    mkdir(&h.home.join(".codex"));
    touch(&h.repo.join("settings.json"));
    touch(&h.repo.join("config.toml"));
    touch(&h.repo.join("agents/reviewer.md"));
    touch(&h.repo.join("cmds/ship.md"));
    symlink(
        h.repo.join("settings.json"),
        h.home.join(".claude/settings.json"),
    )
    .unwrap();
    symlink(
        h.repo.join("config.toml"),
        h.home.join(".codex/config.toml"),
    )
    .unwrap();
    symlink(
        h.repo.join("agents/reviewer.md"),
        h.home.join(".claude/agents/reviewer.md"),
    )
    .unwrap();
    // `commands` itself is a link to a folder of real files and one more link
    mkdir(&h.repo.join("cmds"));
    touch(&h.repo.join("elsewhere/deploy.md"));
    symlink(
        h.repo.join("elsewhere/deploy.md"),
        h.repo.join("cmds/deploy.md"),
    )
    .unwrap();
    symlink(h.repo.join("cmds"), h.home.join(".claude/commands")).unwrap();
    let targets = protected_link_targets(&h.home);
    for expected in [
        h.repo.join("settings.json"),
        h.repo.join("config.toml"),
        h.repo.join("agents/reviewer.md"),
        h.repo.join("cmds"),
        h.repo.join("elsewhere/deploy.md"),
    ] {
        assert!(targets.contains(&expected), "{expected:?} in {targets:?}");
    }
    assert!(!targets.contains(&h.repo));
}

#[test]
fn without_links_nothing_is_added_and_the_rules_do_not_change() {
    let h = home();
    touch(&h.home.join(".claude/settings.json"));
    touch(&h.home.join(".claude/agents/a.md"));
    touch(&h.home.join(".codex/config.toml"));
    assert!(protected_link_targets(&h.home).is_empty());
    assert!(protected_link_targets(&h.home.join("missing")).is_empty());

    let base = paths().with_protected_links(protected_link_targets(&h.home));
    let plain = paths();
    let profile = balanced_profile();
    let (a, b) = (
        claude_settings("/y", "s1", Path::new("/w/ws"), &profile, &base, true),
        claude_settings("/y", "s1", Path::new("/w/ws"), &profile, &plain, true),
    );
    assert_eq!(a.to_string(), b.to_string());
    let (a, b) = (
        codex_config(
            "/y",
            "s1",
            Path::new("/w/ws"),
            &profile,
            Path::new("/Users/u"),
            &base,
        ),
        codex_config(
            "/y",
            "s1",
            Path::new("/w/ws"),
            &profile,
            Path::new("/Users/u"),
            &plain,
        ),
    );
    assert_eq!(a.config_toml, b.config_toml);
}

#[test]
fn a_link_that_leads_nowhere_is_ignored() {
    let h = home();
    mkdir(&h.home.join(".claude"));
    symlink(
        h.repo.join("gone.json"),
        h.home.join(".claude/settings.json"),
    )
    .unwrap();
    symlink(h.repo.join("gone"), h.home.join(".codex")).unwrap();
    assert!(protected_link_targets(&h.home).is_empty());
}

fn paths() -> SandboxPaths {
    SandboxPaths::new(
        PathBuf::from("/Users/u/Library/Application Support/Switchyard"),
        PathBuf::from("/Users/u/Library/Application Support/Switchyard/core.sock"),
        PathBuf::from("/private/tmp/sw/agent-s1.sock"),
    )
}

fn deny_write(paths: &SandboxPaths, workspace: &str) -> Vec<String> {
    let s = claude_settings(
        "/y",
        "s1",
        Path::new(workspace),
        &balanced_profile(),
        paths,
        true,
    );
    s["sandbox"]["filesystem"]["denyWrite"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .map(String::from)
        .collect()
}

#[test]
fn both_sandboxes_deny_writing_the_real_targets_next_to_the_lexical_locations() {
    for platform in [SandboxPlatform::MacOs, SandboxPlatform::Linux] {
        let mut p = paths().with_protected_links(vec![
            PathBuf::from("/Users/u/dotfiles/claude"),
            PathBuf::from("/Users/u/dotfiles/codex.toml"),
        ]);
        p.platform = platform;
        let deny = deny_write(&p, "/w/ws");
        let at = |s: &str| {
            deny.iter()
                .position(|d| d == s)
                .unwrap_or_else(|| panic!("{s} in {deny:?}"))
        };
        assert!(at("~/.claude") < at("/Users/u/dotfiles/claude"));
        assert!(deny.contains(&"~/.codex".to_string()));
        assert!(deny.contains(&"/Users/u/dotfiles/codex.toml".to_string()));

        let toml = codex_config(
            "/y",
            "s1",
            Path::new("/w/ws"),
            &balanced_profile(),
            Path::new("/Users/u"),
            &p,
        )
        .config_toml;
        assert!(
            toml.contains("\"/Users/u/dotfiles/claude\" = \"read\""),
            "{toml}"
        );
        assert!(
            toml.contains("\"/Users/u/dotfiles/codex.toml\" = \"read\""),
            "{toml}"
        );
        let read_only = codex_config_read_only(
            "/y",
            "s1",
            Path::new("/w/ws"),
            &balanced_profile(),
            Path::new("/Users/u"),
            &p,
        )
        .config_toml;
        assert!(read_only.contains("\"/Users/u/dotfiles/claude\" = \"read\""));
    }
}

#[test]
fn a_target_inside_the_workspace_is_denied_but_one_that_holds_the_workspace_is_not() {
    let p = paths().with_protected_links(vec![
        PathBuf::from("/w/ws/dotfiles/claude"),
        PathBuf::from("/w"),
    ]);
    let deny = deny_write(&p, "/w/ws");
    assert!(
        deny.contains(&"/w/ws/dotfiles/claude".to_string()),
        "{deny:?}"
    );
    assert!(
        !deny.contains(&"/w".to_string()),
        "denying it would deny the workspace"
    );
    let toml = codex_config(
        "/y",
        "s1",
        Path::new("/w/ws"),
        &balanced_profile(),
        Path::new("/Users/u"),
        &p,
    )
    .config_toml;
    assert!(toml.contains("\"/w/ws/dotfiles/claude\" = \"read\""));
    assert!(!toml.contains("\"/w\" = "));
}

// ---- the hook guardrail ----

fn evaluate_write(links: &[PathBuf], workspace: &Path, tool: &str, input: Value) -> (M, C, String) {
    let mut ctx = Context::new(workspace.to_path_buf(), None, balanced_profile());
    ctx.protected_links = links.to_vec();
    let check = HookCheck {
        session_id: "s1".into(),
        tool_name: tool.into(),
        tool_input: input,
        cwd: Some(workspace.to_string_lossy().into()),
    };
    let v = evaluate(&check, &ctx, &BTreeMap::new(), &[]);
    (v.mode, v.capability, v.reason)
}

#[test]
fn the_guardrail_blocks_writes_to_a_link_target_but_not_to_the_rest_of_the_repository() {
    let h = home();
    touch(&h.repo.join("claude/settings.json"));
    touch(&h.repo.join("README.md"));
    symlink(h.repo.join("claude"), h.home.join(".claude")).unwrap();
    let links = protected_link_targets(&h.home);
    // the agent works inside the dotfiles repository itself
    let ws = h.repo.clone();
    for (tool, input) in [
        (
            "Write",
            json!({"file_path": h.repo.join("claude/settings.json"), "content": "{}"}),
        ),
        (
            "Edit",
            json!({"file_path": h.home.join(".claude/settings.json"), "old_string": "a", "new_string": "b"}),
        ),
        (
            "Write",
            json!({"file_path": h.repo.join("claude/agents/new.md"), "content": "x"}),
        ),
        (
            "Bash",
            json!({"command": "echo '{}' > claude/settings.json"}),
        ),
        (
            "Bash",
            json!({"command": format!("tee {} < /dev/null", h.home.join(".claude/settings.json").display())}),
        ),
    ] {
        let (mode, _, reason) = evaluate_write(&links, &ws, tool, input.clone());
        assert_eq!(mode, M::Block, "{tool} {input}: {reason}");
        let without = evaluate_write(&[], &ws, tool, input.clone());
        assert_ne!(
            without.0,
            M::Block,
            "before the fix this was allowed: {tool} {input}"
        );
    }
    let (mode, _, reason) = evaluate_write(
        &links,
        &ws,
        "Write",
        json!({"file_path": h.repo.join("README.md"), "content": "x"}),
    );
    assert_eq!(mode, M::Allow, "{reason}");
}

#[test]
fn a_link_target_holding_the_workspace_does_not_block_the_workspace() {
    let h = home();
    mkdir(&h.repo.join("sub"));
    let ws = h.repo.join("sub");
    let (mode, _, reason) = evaluate_write(
        std::slice::from_ref(&h.repo),
        &ws,
        "Write",
        json!({"file_path": ws.join("a.txt"), "content": "x"}),
    );
    assert_eq!(mode, M::Allow, "{reason}");
}

#[test]
fn a_workspace_that_is_the_linked_tool_directory_still_cannot_change_what_steers_agents() {
    let h = home();
    let ws = h.repo.join("claude");
    touch(&ws.join("settings.json"));
    touch(&ws.join("hooks/check.sh"));
    touch(&ws.join("README.md"));
    symlink(&ws, h.home.join(".claude")).unwrap();
    let links = protected_link_targets(&h.home);
    let write = |file: &str| {
        evaluate_write(
            &links,
            &ws,
            "Write",
            json!({"file_path": ws.join(file), "content": "x"}),
        )
        .0
    };
    assert_eq!(write("README.md"), M::Allow);
    assert_ne!(write("settings.json"), M::Allow);
    assert_ne!(write("hooks/check.sh"), M::Allow);
    let deny = deny_write(&paths().with_protected_links(links), ws.to_str().unwrap());
    assert!(deny.contains(&ws.join("settings.json").display().to_string()));
    assert!(deny.contains(&ws.join("hooks").display().to_string()));
    assert!(!deny.contains(&ws.display().to_string()));
}
