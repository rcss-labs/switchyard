//! Runs the real `claude` and `codex` against temporary homes and a local marketplace.
//! Ignored by default: `cargo test -p switchyard-extensions --test real_cli -- --ignored`.
//! Never touches the real ~/.claude or ~/.codex: HOME, CLAUDE_CONFIG_DIR and CODEX_HOME all
//! point into the temp directory.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use switchyard_extensions::*;
use switchyard_proto::model::{AgentKind, ExtensionKind, ExtensionScope};

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn make_marketplace(root: &Path, version: &str) {
    write(
        &root.join(".claude-plugin/marketplace.json"),
        r#"{"name":"labmkt","owner":{"name":"lab"},"plugins":[{"name":"demo","source":"./plugins/demo","description":"Demo plugin","version":"VER"}]}"#.replace("VER", version).as_str(),
    );
    write(
        &root.join(".agents/plugins/marketplace.json"),
        r#"{"name":"labmkt","plugins":[{"name":"demo","source":{"source":"local","path":"./plugins/demo"},"policy":{"installation":"AVAILABLE"},"category":"Productivity"}]}"#,
    );
    let plugin = root.join("plugins/demo");
    write(
        &plugin.join(".claude-plugin/plugin.json"),
        &format!(r#"{{"name":"demo","description":"Demo plugin","version":"{version}"}}"#),
    );
    write(
        &plugin.join(".codex-plugin/plugin.json"),
        &format!(
            r#"{{"name":"demo","version":"{version}","description":"Demo plugin","skills":"./skills/"}}"#
        ),
    );
    write(
        &plugin.join("skills/hello/SKILL.md"),
        "---\nname: hello\ndescription: Says hello\n---\n# Hello\n",
    );
    write(
        &plugin.join("hooks/hooks.json"),
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo hi"}]}]}}"#,
    );
    write(
        &plugin.join(".mcp.json"),
        r#"{"mcpServers":{"x":{"command":"echo"}}}"#,
    );
    write(&plugin.join("README.md"), "# Demo readme");
}

#[test]
#[ignore = "needs the claude and codex CLIs; uses temp homes only"]
fn full_lifecycle_against_real_clis() {
    let tmp_guard = tempfile::tempdir().unwrap();
    let tmp = tmp_guard.path().canonicalize().unwrap();
    let home = tmp.join("home");
    let mkt = tmp.join("mkt");
    fs::create_dir_all(&home).unwrap();
    make_marketplace(&mkt, "1.0.0");
    let ext = Extensions::new(Arc::new(SystemRunner), home.clone());
    let mkt_source = mkt.to_str().unwrap();

    // Marketplaces for both CLIs.
    for agent in [AgentKind::Claude, AgentKind::Codex] {
        let m = ext.add_marketplace(agent, mkt_source).unwrap();
        assert_eq!(m.name, "labmkt");
        assert_eq!(m.source, mkt_source);
    }
    let all = ext.marketplaces().unwrap();
    assert_eq!(all.iter().filter(|m| m.name == "labmkt").count(), 2);

    // Available before install, with the runs-code preview from the marketplace data.
    for agent in [AgentKind::Claude, AgentKind::Codex] {
        let available = ext.available(Some(agent), Some("demo")).unwrap();
        let demo = available
            .iter()
            .find(|p| p.marketplace == "labmkt")
            .unwrap();
        assert!(!demo.installed);
        let listed = demo.runs_code.clone().unwrap();
        assert!(
            listed.contains(&"hooks".to_string()) && listed.contains(&"mcp_servers".to_string()),
            "{listed:?}"
        );
        let preview = ext
            .runs_code_preview(agent, "demo", "labmkt")
            .unwrap()
            .unwrap();
        assert!(
            preview.contains(&"hooks".to_string()) && preview.contains(&"mcp_servers".to_string()),
            "{preview:?}"
        );
    }

    // Install, list, detail.
    let claude = ext.install(AgentKind::Claude, "demo", "labmkt").unwrap();
    assert!(claude.enabled && claude.can_toggle && claude.can_remove);
    assert!(
        claude.runs_code.contains(&"hooks".to_string())
            && claude.runs_code.contains(&"mcp_servers".to_string())
    );
    let codex = ext.install(AgentKind::Codex, "demo", "labmkt").unwrap();
    assert!(codex.enabled && !codex.can_toggle && codex.can_remove);
    assert!(ext
        .available(Some(AgentKind::Claude), Some("demo"))
        .unwrap()
        .iter()
        .any(|p| p.name == "demo" && p.installed));

    let skills = ext
        .list(&ListFilter {
            kind: Some(ExtensionKind::Skill),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        skills
            .iter()
            .filter(|s| s.name == "hello" && s.scope == ExtensionScope::Plugin)
            .count(),
        2
    );
    let detail = ext.get(&claude.id).unwrap();
    assert_eq!(detail.markdown, "# Demo readme");
    assert_eq!(detail.skills.len(), 1);
    assert!(detail.files.iter().any(|f| f == "hooks/hooks.json"));

    // Toggle: works for Claude, reported as unsupported for Codex.
    let off = ext.set_enabled(&claude.id, false).unwrap();
    assert!(!off.enabled);
    assert!(ext.set_enabled(&claude.id, true).unwrap().enabled);
    assert!(matches!(
        ext.set_enabled(&codex.id, false),
        Err(ExtensionsError::Unsupported(_))
    ));

    // Update picks up a new version from the local marketplace.
    make_marketplace(&mkt, "1.1.0");
    assert_eq!(
        ext.update(&claude.id).unwrap().version.as_deref(),
        Some("1.1.0")
    );
    assert_eq!(
        ext.update(&codex.id).unwrap().version.as_deref(),
        Some("1.1.0")
    );

    // Stand-alone user skill: listed, removed with only its own folder.
    write(
        &home.join(".claude/skills/mine/SKILL.md"),
        "---\nname: mine\ndescription: Mine\n---\n",
    );
    write(
        &home.join(".claude/skills/other/SKILL.md"),
        "---\nname: other\ndescription: Other\n---\n",
    );
    let list = ext
        .list(&ListFilter {
            agent: Some(AgentKind::Claude),
            kind: Some(ExtensionKind::Skill),
            ..Default::default()
        })
        .unwrap();
    let mine = list.iter().find(|s| s.name == "mine").unwrap();
    ext.remove(&mine.id).unwrap();
    assert!(
        !home.join(".claude/skills/mine").exists() && home.join(".claude/skills/other").exists()
    );

    // Remove plugins and marketplaces.
    ext.remove(&claude.id).unwrap();
    ext.remove(&codex.id).unwrap();
    assert!(ext
        .list(&ListFilter {
            kind: Some(ExtensionKind::Plugin),
            ..Default::default()
        })
        .unwrap()
        .iter()
        .all(|p| p.name != "demo"));
    for agent in [AgentKind::Claude, AgentKind::Codex] {
        ext.remove_marketplace(agent, "labmkt").unwrap();
    }
    assert!(ext
        .marketplaces()
        .unwrap()
        .iter()
        .all(|m| m.name != "labmkt"));

    // The real home was never used.
    assert!(!home.join(".codex/auth.json").exists());
}
