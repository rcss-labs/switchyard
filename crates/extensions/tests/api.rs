use serde_json::json;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_extensions::*;
use switchyard_proto::model::{AgentKind, ExtensionKind, ExtensionScope};

type Handler = dyn Fn(&str) -> Option<String> + Send + Sync;

/// Fake CLI: the handler receives "program arg arg ..." and returns stdout (None = exit 1).
struct Fake {
    calls: Mutex<Vec<CommandSpec>>,
    handler: Box<Handler>,
}

impl CommandRunner for Fake {
    fn run(&self, spec: &CommandSpec) -> Result<CommandOutput, RunError> {
        self.calls.lock().unwrap().push(spec.clone());
        let line = format!("{} {}", spec.program, spec.args.join(" "));
        Ok(match (self.handler)(&line) {
            Some(stdout) => CommandOutput {
                status: 0,
                stdout,
                stderr: String::new(),
            },
            None => CommandOutput {
                status: 1,
                stdout: String::new(),
                stderr: format!("unexpected: {line}"),
            },
        })
    }
}

fn setup(
    handler: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
) -> (tempfile::TempDir, Arc<Fake>, Extensions) {
    let home = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake {
        calls: Mutex::new(vec![]),
        handler: Box::new(handler),
    });
    let ext = Extensions::new(fake.clone(), home.path().to_path_buf());
    (home, fake, ext)
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn skill_md(name: &str, description: &str) -> String {
    format!("---\nname: {name}\ndescription: {description}\n---\n# {name}\n")
}

const EMPTY_CODEX: &str = r#"{"installed":[],"available":[]}"#;

fn claude_only(plugins: serde_json::Value) -> impl Fn(&str) -> Option<String> + Send + Sync {
    move |line| {
        if line.starts_with("claude plugin list") && !line.contains("--available") {
            Some(plugins.to_string())
        } else if line.starts_with("codex plugin list") {
            Some(EMPTY_CODEX.into())
        } else {
            None
        }
    }
}

#[test]
fn lists_claude_plugin_with_its_skills_and_runs_code_flags() {
    let tmp = tempfile::tempdir().unwrap();
    let install = tmp.path().join("cache/demo");
    write(
        &install.join(".claude-plugin/plugin.json"),
        r#"{"name":"demo","description":"Demo plugin","version":"1.0.0"}"#,
    );
    write(
        &install.join("skills/hello/SKILL.md"),
        &skill_md("hello", "Says hello"),
    );
    write(&install.join("hooks/hooks.json"), "{}");
    let plugins = json!([
        {"id":"demo@labmkt","version":"1.0.0","scope":"user","enabled":false,
         "installPath": install, "mcpServers":{"x":{"command":"echo"}}},
        {"id":"cc-plugin-privacy@builtin","version":"unknown","scope":"user","enabled":true,
         "displayName":"Privacy","summary":"Blocks emails"}
    ]);
    let (_home, _fake, ext) = setup(claude_only(plugins));
    let all = ext.list(&ListFilter::default()).unwrap();

    let plugin = all
        .iter()
        .find(|e| e.name == "demo" && e.kind == ExtensionKind::Plugin)
        .unwrap();
    assert_eq!(plugin.agent, AgentKind::Claude);
    assert_eq!(plugin.scope, ExtensionScope::User);
    assert_eq!(plugin.description, "Demo plugin");
    assert_eq!(plugin.source.as_deref(), Some("labmkt"));
    assert!(!plugin.enabled && plugin.can_toggle && plugin.can_remove);
    assert_eq!(plugin.runs_code, vec!["hooks", "mcp_servers"]);

    let skill = all.iter().find(|e| e.kind == ExtensionKind::Skill).unwrap();
    assert_eq!(skill.name, "hello");
    assert_eq!(skill.scope, ExtensionScope::Plugin);
    assert_eq!(skill.plugin_id.as_deref(), Some(plugin.id.as_str()));
    assert!(!skill.can_toggle && !skill.can_remove && !skill.enabled);

    let builtin = all
        .iter()
        .find(|e| e.scope == ExtensionScope::Builtin)
        .unwrap();
    assert!(builtin.can_toggle && !builtin.can_remove);
    assert_eq!(builtin.description, "Blocks emails");
}

#[test]
fn broken_user_skills_are_listed_with_a_note_and_never_followed_out() {
    let (home, _fake, ext) = setup(claude_only(json!([])));
    let skills = home.path().join(".claude/skills");
    write(
        &skills.join("good/SKILL.md"),
        &skill_md("good", "A fine skill"),
    );
    fs::create_dir_all(skills.join("empty")).unwrap();
    std::os::unix::fs::symlink("/nonexistent/target", skills.join("dangling")).unwrap();
    let outside = tempfile::tempdir().unwrap();
    write(&outside.path().join("secret.md"), "TOPSECRET");
    fs::create_dir_all(skills.join("sneaky")).unwrap();
    std::os::unix::fs::symlink(
        outside.path().join("secret.md"),
        skills.join("sneaky/SKILL.md"),
    )
    .unwrap();
    fs::create_dir_all(skills.join(".trash")).unwrap();
    fs::create_dir_all(skills.join("bad name")).unwrap();

    let list = ext
        .list(&ListFilter {
            agent: Some(AgentKind::Claude),
            ..Default::default()
        })
        .unwrap();
    let by = |n: &str| {
        list.iter()
            .find(|e| e.name == n)
            .unwrap_or_else(|| panic!("{n} missing"))
    };
    assert_eq!(by("good").description, "A fine skill");
    assert!(by("good").can_remove && !by("good").can_toggle);
    assert!(by("empty").description.contains("SKILL.md"));
    assert!(by("dangling").description.contains("broken"));
    assert!(!by("sneaky").description.contains("TOPSECRET"));
    assert!(list
        .iter()
        .all(|e| e.name != ".trash" && e.name != "bad name"));

    let detail = ext.get(&by("sneaky").id).unwrap();
    assert!(!detail.markdown.contains("TOPSECRET"));
    assert!(detail.files.iter().all(|f| f != "SKILL.md"));
}

#[test]
fn listing_hundreds_of_skills_is_fast() {
    let (home, _fake, ext) = setup(claude_only(json!([])));
    for i in 0..600 {
        write(
            &home
                .path()
                .join(format!(".claude/skills/skill-{i}/SKILL.md")),
            &skill_md(&format!("skill-{i}"), "d"),
        );
    }
    let started = std::time::Instant::now();
    let list = ext
        .list(&ListFilter {
            agent: Some(AgentKind::Claude),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(list.len(), 600);
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[test]
fn project_skills_come_from_the_repo_path() {
    let (_home, _fake, ext) = setup(claude_only(json!([])));
    let repo = tempfile::tempdir().unwrap();
    write(
        &repo.path().join(".claude/skills/local/SKILL.md"),
        &skill_md("local", "Project skill"),
    );
    write(
        &repo.path().join(".agents/skills/cx/SKILL.md"),
        &skill_md("cx", "Codex project skill"),
    );
    let list = ext
        .list(&ListFilter {
            repo_path: Some(repo.path().to_path_buf()),
            ..Default::default()
        })
        .unwrap();
    let local = list.iter().find(|e| e.name == "local").unwrap();
    assert_eq!(
        (local.scope, local.agent),
        (ExtensionScope::Project, AgentKind::Claude)
    );
    let cx = list.iter().find(|e| e.name == "cx").unwrap();
    assert_eq!(
        (cx.scope, cx.agent),
        (ExtensionScope::Project, AgentKind::Codex)
    );
    assert!(!local.can_remove);
    assert_eq!(ext.get(&local.id).unwrap().extension.name, "local");
}

#[test]
fn lists_codex_plugins_and_system_skills() {
    let codex = json!({"installed":[{"pluginId":"demo@labmkt","name":"demo","marketplaceName":"labmkt",
        "version":"1.0.0","installed":true,"enabled":true}],"available":[]});
    let (home, _fake, ext) = setup(move |line| {
        if line.starts_with("codex plugin list") {
            Some(codex.to_string())
        } else if line.starts_with("claude plugin list") {
            Some("[]".into())
        } else {
            None
        }
    });
    let cache = home.path().join(".codex/plugins/cache/labmkt/demo/1.0.0");
    write(
        &cache.join(".codex-plugin/plugin.json"),
        r#"{"name":"demo","description":"Codex demo"}"#,
    );
    write(&cache.join(".mcp.json"), "{}");
    write(
        &home
            .path()
            .join(".codex/skills/.system/skill-creator/SKILL.md"),
        &skill_md("skill-creator", "Make skills"),
    );
    write(
        &home.path().join(".agents/skills/mine/SKILL.md"),
        &skill_md("mine", "Mine"),
    );
    let list = ext
        .list(&ListFilter {
            agent: Some(AgentKind::Codex),
            ..Default::default()
        })
        .unwrap();
    let plugin = list
        .iter()
        .find(|e| e.kind == ExtensionKind::Plugin)
        .unwrap();
    assert_eq!(plugin.description, "Codex demo");
    assert!(plugin.enabled && !plugin.can_toggle && plugin.can_remove);
    assert_eq!(plugin.runs_code, vec!["mcp_servers"]);
    let sys = list.iter().find(|e| e.name == "skill-creator").unwrap();
    assert_eq!(sys.scope, ExtensionScope::Builtin);
    assert!(!sys.can_remove);
    assert!(list.iter().find(|e| e.name == "mine").unwrap().can_remove);
}

#[test]
fn toggling_claude_plugin_uses_the_cli_and_checks_the_result() {
    let state = Arc::new(Mutex::new(true));
    let st = state.clone();
    let (_home, fake, ext) = setup(move |line| {
        if line.starts_with("claude plugin list") {
            Some(
                json!([{"id":"demo@labmkt","scope":"user","enabled":*st.lock().unwrap()}])
                    .to_string(),
            )
        } else if line.starts_with("codex plugin list") {
            Some(EMPTY_CODEX.into())
        } else if line.starts_with("claude plugin disable demo@labmkt --scope user") {
            *st.lock().unwrap() = false;
            Some("{}".into())
        } else {
            None
        }
    });
    let id = ext.list(&ListFilter::default()).unwrap()[0].id.clone();
    let after = ext.set_enabled(&id, false).unwrap();
    assert!(!after.enabled);
    assert!(fake
        .calls
        .lock()
        .unwrap()
        .iter()
        .any(|c| c.args[..3] == ["plugin", "disable", "demo@labmkt"]));
}

#[test]
fn unsupported_operations_error_instead_of_doing_nothing() {
    let codex = json!({"installed":[{"pluginId":"demo@labmkt","name":"demo","marketplaceName":"labmkt","enabled":true}],"available":[]});
    let (home, _fake, ext) = setup(move |line| {
        if line.starts_with("codex plugin list") {
            Some(codex.to_string())
        } else if line.starts_with("claude plugin list") {
            Some("[]".into())
        } else {
            None
        }
    });
    write(
        &home.path().join(".claude/skills/s/SKILL.md"),
        &skill_md("s", "d"),
    );
    let list = ext.list(&ListFilter::default()).unwrap();
    let codex_plugin = list.iter().find(|e| e.agent == AgentKind::Codex).unwrap();
    assert!(matches!(
        ext.set_enabled(&codex_plugin.id, false),
        Err(ExtensionsError::Unsupported(_))
    ));
    let skill = list.iter().find(|e| e.name == "s").unwrap();
    assert!(matches!(
        ext.set_enabled(&skill.id, false),
        Err(ExtensionsError::Unsupported(_))
    ));
}

#[test]
fn removing_a_user_skill_deletes_only_its_own_directory() {
    let (home, _fake, ext) = setup(claude_only(json!([])));
    let skills = home.path().join(".claude/skills");
    write(&skills.join("a/SKILL.md"), &skill_md("a", "d"));
    write(&skills.join("a/scripts/run.sh"), "x");
    write(&skills.join("b/SKILL.md"), &skill_md("b", "d"));
    let id = ext
        .list(&ListFilter::default())
        .unwrap()
        .into_iter()
        .find(|e| e.name == "a")
        .unwrap()
        .id;
    ext.remove(&id).unwrap();
    assert!(!skills.join("a").exists());
    assert!(skills.join("b/SKILL.md").exists());
}

#[test]
fn removing_a_symlinked_skill_removes_the_link_not_the_target() {
    let (home, _fake, ext) = setup(claude_only(json!([])));
    let target = tempfile::tempdir().unwrap();
    write(&target.path().join("SKILL.md"), &skill_md("linked", "d"));
    fs::create_dir_all(home.path().join(".claude/skills")).unwrap();
    std::os::unix::fs::symlink(target.path(), home.path().join(".claude/skills/linked")).unwrap();
    let id = ext
        .list(&ListFilter::default())
        .unwrap()
        .into_iter()
        .find(|e| e.name == "linked")
        .unwrap()
        .id;
    ext.remove(&id).unwrap();
    assert!(fs::symlink_metadata(home.path().join(".claude/skills/linked")).is_err());
    assert!(target.path().join("SKILL.md").exists());
}

#[test]
fn plugin_skills_builtins_and_forged_ids_cannot_be_removed() {
    let tmp = tempfile::tempdir().unwrap();
    let install = tmp.path().join("p");
    write(
        &install.join("skills/hello/SKILL.md"),
        &skill_md("hello", "d"),
    );
    let plugins = json!([{"id":"demo@m","scope":"user","enabled":true,"installPath":install},
        {"id":"cc-plugin-x@builtin","scope":"user","enabled":true}]);
    let (home, _fake, ext) = setup(claude_only(plugins));
    write(
        &home.path().join(".codex/skills/.system/sc/SKILL.md"),
        &skill_md("sc", "d"),
    );
    let list = ext.list(&ListFilter::default()).unwrap();
    for e in list
        .iter()
        .filter(|e| e.scope == ExtensionScope::Plugin || e.scope == ExtensionScope::Builtin)
    {
        assert!(!e.can_remove, "{}", e.id);
        assert!(ext.remove(&e.id).is_err(), "{}", e.id);
    }
    for forged in [
        "claude:skill:user:-:../../etc",
        "claude:skill:user:-:a/b",
        "claude:skill:user:-:..",
        "claude:skill:user:-:-rf",
        "codex:skill:user:-:x",
        "nonsense",
        "",
        "claude:plugin:user:-:--help@m",
    ] {
        assert!(ext.remove(forged).is_err(), "{forged}");
        assert!(ext.get(forged).is_err(), "{forged}");
    }
    assert!(home.path().join(".codex/skills/.system/sc").exists());
}

#[test]
fn install_validates_and_passes_argv_without_flags_from_input() {
    let (_home, fake, ext) = setup(|line| {
        if line.starts_with("claude plugin install demo@labmkt --scope user") {
            Some(r#"{"outcome":"ok"}"#.into())
        } else if line.starts_with("claude plugin list") {
            Some(json!([{"id":"demo@labmkt","scope":"user","enabled":true}]).to_string())
        } else {
            None
        }
    });
    for (name, mkt) in [
        ("-x", "m"),
        ("demo", "--help"),
        ("../x", "m"),
        ("a b", "m"),
        ("", "m"),
        ("demo", "m@x"),
    ] {
        assert!(
            matches!(
                ext.install(AgentKind::Claude, name, mkt),
                Err(ExtensionsError::Invalid(_))
            ),
            "{name} {mkt}"
        );
    }
    assert!(fake.calls.lock().unwrap().is_empty());
    let installed = ext.install(AgentKind::Claude, "demo", "labmkt").unwrap();
    assert_eq!(installed.name, "demo");
}

#[test]
fn cli_failure_message_is_kept_but_tokens_in_urls_are_removed() {
    let (_home, _fake, ext) = setup(|line| {
        if line.starts_with("claude plugin marketplace add") {
            None
        } else {
            Some("[]".into())
        }
    });
    // The fake's stderr echoes the command line, which carries the source.
    let err = ext
        .add_marketplace(AgentKind::Claude, "https://user:s3cr3t@example.com/x.git")
        .unwrap_err();
    let text = err.to_string();
    assert!(text.contains("unexpected"), "{text}");
    assert!(!text.contains("s3cr3t"), "{text}");
}

#[test]
fn redaction_covers_userinfo_query_and_known_token_shapes() {
    let r = redact("clone https://u:p4ss@h.com/a.git?token=abc failed; ghp_abcdefghijklmnopqrstuvwxyz0123456789 used");
    assert!(
        !r.contains("p4ss") && !r.contains("abc ") && !r.contains("ghp_abc"),
        "{r}"
    );
    assert!(r.contains("h.com/a.git"));
}

#[test]
fn marketplace_sources_are_validated() {
    for ok in [
        "owner/repo",
        "owner/repo@v1",
        "https://github.com/o/r.git",
        "git@github.com:o/r.git",
        "/abs/path",
    ] {
        assert!(validate_marketplace_source(ok).is_ok(), "{ok}");
    }
    for bad in [
        "-x",
        "--scope",
        "a b",
        "",
        "ftp://x/y",
        "owner",
        "rel/../x/y z",
        "https://h/\nx",
        "file:///etc",
    ] {
        assert!(validate_marketplace_source(bad).is_err(), "{bad}");
    }
}

#[test]
fn lists_marketplaces_for_both_clis_with_redacted_sources() {
    let (_home, fake, ext) = setup(|line| {
        if line.starts_with("claude plugin marketplace list") {
            Some(
                json!([{"name":"a","source":"github","repo":"o/r"},
                {"name":"b","source":"git","url":"https://u:tok@h.com/x.git"},
                {"name":"c","source":"directory","path":"/p"}])
                .to_string(),
            )
        } else if line.starts_with("codex plugin marketplace list") {
            Some(json!({"marketplaces":[{"name":"d","root":"/r","marketplaceSource":{"sourceType":"git","source":"https://h.com/y.git"}},
                {"name":"e","root":"/bundled"}]}).to_string())
        } else {
            None
        }
    });
    let m = ext.marketplaces().unwrap();
    let src = |n: &str| m.iter().find(|x| x.name == n).unwrap().source.clone();
    assert_eq!(src("a"), "o/r");
    assert_eq!(src("b"), "https://***@h.com/x.git");
    assert_eq!(src("c"), "/p");
    assert_eq!(src("d"), "https://h.com/y.git");
    assert_eq!(src("e"), "/bundled");
    assert_eq!(m.iter().filter(|x| x.agent == AgentKind::Codex).count(), 2);
    drop(fake);
}

#[test]
fn marketplace_add_and_remove_use_cli_commands() {
    let (_home, fake, ext) = setup(|line| {
        if line.starts_with("codex plugin marketplace add o/r --json") {
            Some(r#"{"marketplaceName":"r"}"#.into())
        } else if line.starts_with("codex plugin marketplace list") {
            Some(json!({"marketplaces":[{"name":"r","root":"/x","marketplaceSource":{"source":"https://github.com/o/r.git"}}]}).to_string())
        } else if line.starts_with("codex plugin marketplace remove r") {
            Some("{}".into())
        } else {
            None
        }
    });
    assert_eq!(
        ext.add_marketplace(AgentKind::Codex, "o/r").unwrap().name,
        "r"
    );
    ext.remove_marketplace(AgentKind::Codex, "r").unwrap();
    assert!(ext.remove_marketplace(AgentKind::Codex, "-r").is_err());
    assert!(ext.remove_marketplace(AgentKind::Codex, "a/b").is_err());
    assert_eq!(fake.calls.lock().unwrap().len(), 3);
}

#[test]
fn available_merges_installed_filters_by_query_and_agent() {
    let (_home, _fake, ext) = setup(|line| {
        if line.starts_with("claude plugin list --json --available") {
            Some(json!({"installed":[{"id":"demo@m","scope":"user","enabled":true}],
                "available":[{"pluginId":"other@m","name":"other","description":"Does Things","marketplaceName":"m","version":"2"},
                    {"pluginId":"x@n","name":"x","description":"nope","marketplaceName":"n"}]}).to_string())
        } else if line.starts_with("codex plugin list --available --json") {
            Some(json!({"installed":[],"available":[{"pluginId":"cx@m","name":"cx","marketplaceName":"m","version":"1"}]}).to_string())
        } else {
            None
        }
    });
    let all = ext.available(None, None).unwrap();
    assert_eq!(all.len(), 4);
    assert!(all.iter().find(|p| p.name == "demo").unwrap().installed);
    let q = ext
        .available(Some(AgentKind::Claude), Some("things"))
        .unwrap();
    assert_eq!(q.len(), 1);
    assert_eq!(q[0].name, "other");
    assert!(!q[0].installed);
}

#[test]
fn detail_reads_markdown_with_a_cap_and_lists_files_without_following_links() {
    let (home, _fake, ext) = setup(claude_only(json!([])));
    let dir = home.path().join(".claude/skills/big");
    write(
        &dir.join("SKILL.md"),
        &format!(
            "---\nname: big\ndescription: d\n---\n{}",
            "x".repeat(2_000_000)
        ),
    );
    write(&dir.join("sub/file.txt"), "1");
    let outside = tempfile::tempdir().unwrap();
    write(&outside.path().join("leak.txt"), "leak");
    std::os::unix::fs::symlink(outside.path(), dir.join("escape")).unwrap();
    let id = ext
        .list(&ListFilter::default())
        .unwrap()
        .into_iter()
        .find(|e| e.name == "big")
        .unwrap()
        .id;
    let d = ext.get(&id).unwrap();
    assert!(d.markdown.len() < 400_000);
    assert!(
        d.files.contains(&"SKILL.md".to_string()) && d.files.contains(&"sub/file.txt".to_string())
    );
    assert!(d
        .files
        .iter()
        .all(|f| !f.contains("leak") && !f.starts_with("escape")));
}

#[test]
fn plugin_detail_lists_its_skills() {
    let tmp = tempfile::tempdir().unwrap();
    let install = tmp.path().join("p");
    write(&install.join("README.md"), "# Readme");
    write(&install.join("skills/one/SKILL.md"), &skill_md("one", "d"));
    let (_home, _fake, ext) = setup(claude_only(
        json!([{"id":"demo@m","scope":"user","enabled":true,"installPath":install}]),
    ));
    let id = ext
        .list(&ListFilter {
            kind: Some(ExtensionKind::Plugin),
            ..Default::default()
        })
        .unwrap()[0]
        .id
        .clone();
    let d = ext.get(&id).unwrap();
    assert_eq!(d.markdown, "# Readme");
    assert_eq!(d.skills.len(), 1);
    assert_eq!(d.skills[0].name, "one");
}

#[test]
fn runs_code_preview_reads_local_marketplace_entries() {
    let tmp = tempfile::tempdir().unwrap();
    let mkt = tmp.path().join("mkt");
    write(
        &mkt.join(".claude-plugin/marketplace.json"),
        &json!({"name":"m","plugins":[
        {"name":"local","source":"./plugins/local"},
        {"name":"inline","source":"./plugins/inline","mcpServers":{"a":{}}},
        {"name":"remote","source":{"source":"url","url":"https://h.com/x.git"}}]})
        .to_string(),
    );
    write(&mkt.join("plugins/local/hooks/hooks.json"), "{}");
    write(&mkt.join("plugins/inline/x"), "1");
    let mk = mkt.clone();
    let (_home, _fake, ext) = setup(move |line| {
        if line.starts_with("claude plugin marketplace list") {
            Some(
                json!([{"name":"m","source":"directory","path":mk,"installLocation":mk}])
                    .to_string(),
            )
        } else {
            None
        }
    });
    assert_eq!(
        ext.runs_code_preview(AgentKind::Claude, "local", "m")
            .unwrap(),
        Some(vec!["hooks".to_string()])
    );
    assert_eq!(
        ext.runs_code_preview(AgentKind::Claude, "inline", "m")
            .unwrap(),
        Some(vec!["mcp_servers".to_string()])
    );
    assert_eq!(
        ext.runs_code_preview(AgentKind::Claude, "remote", "m")
            .unwrap(),
        None
    );
}

#[test]
fn system_runner_times_out_and_reports_missing_programs() {
    let r = SystemRunner;
    let spec = |program: &str, args: &[&str], ms| CommandSpec {
        program: program.into(),
        args: args.iter().map(|s| s.to_string()).collect(),
        env: vec![],
        cwd: None,
        timeout: Duration::from_millis(ms),
    };
    assert!(matches!(
        r.run(&spec("sleep", &["5"], 200)),
        Err(RunError::Timeout)
    ));
    assert!(matches!(
        r.run(&spec("/nonexistent/prog", &[], 200)),
        Err(RunError::Spawn(_))
    ));
    let out = r
        .run(&spec("sh", &["-c", "echo hi; echo err >&2; exit 3"], 5000))
        .unwrap();
    assert_eq!(
        (out.status, out.stdout.trim(), out.stderr.trim()),
        (3, "hi", "err")
    );
}

#[test]
fn cli_environment_points_at_the_given_home() {
    let (home, fake, ext) = setup(claude_only(json!([])));
    ext.list(&ListFilter::default()).unwrap();
    let calls = fake.calls.lock().unwrap();
    let env = |k: &str| {
        calls[0]
            .env
            .iter()
            .find(|(a, _)| a == k)
            .map(|(_, v)| v.clone())
    };
    assert_eq!(env("HOME").as_deref(), home.path().to_str());
    assert!(env("CLAUDE_CONFIG_DIR").unwrap().ends_with("/.claude"));
    assert!(env("CODEX_HOME").unwrap().ends_with("/.codex"));
}

#[test]
fn available_fills_runs_code_with_one_catalog_read_per_marketplace() {
    let tmp = tempfile::tempdir().unwrap();
    let mkt = tmp.path().join("mkt");
    let mut entries = vec![
        json!({"name":"clean","source":"./plugins/clean"}),
        json!({"name":"hooky","source":"./plugins/hooky"}),
        json!({"name":"gone","source":"./plugins/gone"}),
        json!({"name":"remote","source":{"source":"url","url":"https://h.com/x.git"}}),
        json!({"name":"remote-mcp","source":{"source":"url","url":"https://h.com/y.git"},"mcpServers":{"a":{}}}),
    ];
    write(&mkt.join("plugins/clean/README.md"), "x");
    write(&mkt.join("plugins/hooky/hooks/hooks.json"), "{}");
    let mut available = vec![];
    for n in ["clean", "hooky", "gone", "remote", "remote-mcp"] {
        available.push(
            json!({"pluginId":format!("{n}@m"),"name":n,"description":"d","marketplaceName":"m"}),
        );
    }
    for i in 0..500 {
        entries.push(
            json!({"name":format!("p{i}"),"source":{"source":"url","url":"https://h.com/z.git"}}),
        );
        available.push(json!({"pluginId":format!("p{i}@m"),"name":format!("p{i}"),"description":"d","marketplaceName":"m"}));
    }
    write(
        &mkt.join(".claude-plugin/marketplace.json"),
        &json!({"name":"m","plugins":entries}).to_string(),
    );
    let installed_dir = tmp.path().join("inst");
    write(&installed_dir.join(".mcp.json"), "{}");
    let mk = mkt.clone();
    let (_home, fake, ext) = setup(move |line| {
        if line.starts_with("claude plugin marketplace list") {
            Some(
                json!([{"name":"m","source":"directory","path":mk,"installLocation":mk}])
                    .to_string(),
            )
        } else if line.starts_with("claude plugin list --json --available") {
            Some(json!({"installed":[{"id":"inst@m","scope":"user","enabled":true,"installPath":installed_dir}],"available":available}).to_string())
        } else {
            None
        }
    });
    let all = ext.available(Some(AgentKind::Claude), None).unwrap();
    assert_eq!(
        fake.calls.lock().unwrap().len(),
        2,
        "one plugin list and one marketplace list"
    );
    let rc = |n: &str| all.iter().find(|p| p.name == n).unwrap().runs_code.clone();
    assert_eq!(rc("clean"), Some(vec![]));
    assert_eq!(rc("hooky"), Some(vec!["hooks".to_string()]));
    assert_eq!(
        rc("gone"),
        None,
        "files not present, so nothing was checked"
    );
    assert_eq!(rc("remote"), None);
    assert_eq!(rc("remote-mcp"), Some(vec!["mcp_servers".to_string()]));
    assert_eq!(rc("inst"), Some(vec!["mcp_servers".to_string()]));
    assert_eq!(rc("p7"), None);
}

#[test]
fn timeout_kills_the_whole_process_group() {
    let tmp = tempfile::tempdir().unwrap();
    let pidfile = tmp.path().join("pid");
    let script = format!("sleep 30 & echo $! > {}; wait", pidfile.display());
    let started = std::time::Instant::now();
    let r = SystemRunner.run(&CommandSpec {
        program: "sh".into(),
        args: vec!["-c".into(), script],
        env: vec![],
        cwd: None,
        timeout: Duration::from_millis(500),
    });
    assert!(matches!(r, Err(RunError::Timeout)));
    assert!(started.elapsed() < Duration::from_secs(5));
    let pid: i32 = fs::read_to_string(&pidfile)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    // A killed orphan can stay listed as a zombie (state Z) until the system collects it.
    let ps = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let state = String::from_utf8_lossy(&ps.stdout).trim().to_string();
    let alive = !state.is_empty() && !state.starts_with('Z');
    assert!(!alive, "grandchild {pid} survived the timeout");
}

#[test]
fn isolated_run_gives_the_program_its_input_and_only_the_given_environment() {
    std::env::set_var("SWITCHYARD_TEST_LEAK_CANARY", "leaked");
    let spec = CommandSpec {
        program: "sh".into(),
        args: vec![
            "-c".into(),
            "cat; echo \"canary=${SWITCHYARD_TEST_LEAK_CANARY-unset} own=$OWN\"".into(),
        ],
        env: vec![("OWN".into(), "yes".into())],
        cwd: None,
        timeout: Duration::from_secs(5),
    };
    let out = SystemRunner
        .run_isolated(&spec, Some("hello\n"), true, None)
        .unwrap();
    assert_eq!(out.stdout, "hello\ncanary=unset own=yes\n");
    let out = SystemRunner.run_isolated(&spec, None, false, None).unwrap();
    assert_eq!(out.stdout, "canary=leaked own=yes\n");
}

#[test]
fn a_child_in_its_own_session_does_not_keep_the_run_past_its_limit() {
    let tmp = tempfile::tempdir().unwrap();
    let pidfile = tmp.path().join("pid");
    // The shell ends at once; the sleeper left its process group and holds the output pipe.
    let script = format!(
        "perl -MPOSIX -e 'POSIX::setsid(); open F, \">$ARGV[0]\"; print F $$; close F; exec \"sleep\", \"30\"' '{0}' &\nwhile [ ! -s '{0}' ]; do sleep 0.05; done",
        pidfile.display()
    );
    let started = std::time::Instant::now();
    let r = SystemRunner.run(&CommandSpec {
        program: "sh".into(),
        args: vec!["-c".into(), script],
        env: vec![],
        cwd: None,
        timeout: Duration::from_millis(700),
    });
    let took = started.elapsed();
    if let Ok(pid) = fs::read_to_string(&pidfile) {
        let _ = std::process::Command::new("kill").arg(pid.trim()).status();
    }
    assert!(matches!(r, Err(RunError::Timeout)), "{r:?}");
    assert!(took < Duration::from_secs(5), "{took:?}");
}
