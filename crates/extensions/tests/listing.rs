//! Asking both CLIs at once, Codex read from disk when it does not answer, and the warnings.

use serde_json::json;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use switchyard_extensions::*;
use switchyard_proto::model::{AgentKind, ExtensionKind};

type Handler = dyn Fn(&CommandSpec) -> Result<String, RunError> + Send + Sync;

struct Fake {
    calls: Mutex<Vec<String>>,
    handler: Box<Handler>,
}

impl Fake {
    fn count(&self, prefix: &str) -> usize {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c.starts_with(prefix))
            .count()
    }
}

impl CommandRunner for Fake {
    fn run(&self, spec: &CommandSpec) -> Result<CommandOutput, RunError> {
        let line = format!("{} {}", spec.program, spec.args.join(" "));
        self.calls.lock().unwrap().push(line);
        (self.handler)(spec).map(|stdout| CommandOutput {
            status: 0,
            stdout,
            stderr: String::new(),
        })
    }
}

fn setup(
    handler: impl Fn(&CommandSpec) -> Result<String, RunError> + Send + Sync + 'static,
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

fn skill_md(name: &str) -> String {
    format!("---\nname: {name}\ndescription: About {name}\n---\n# {name}\n")
}

/// Claude answers with no plugins, Codex never answers.
fn codex_hangs(spec: &CommandSpec) -> Result<String, RunError> {
    if spec.program == "codex" {
        Err(RunError::Timeout)
    } else {
        Ok("[]".into())
    }
}

const CONFIG: &str = r#"
# comment
model = "gpt"

[marketplaces.brag]
source_type = "git"
source = "https://example.invalid/brag.git"

[plugins."brag@brag"]
enabled = true

  [plugins."unslop@heydamir"]
  # switched off
  enabled = false   # by the owner

[plugins."plain@brag".extra]
enabled = false

[mcp_servers.x]
args = [
  ["a", "b"],
]
[projects."/tmp/a.b]"]
trust = "x"
"#;

fn codex_home_on_disk(home: &Path) {
    let codex = home.join(".codex");
    write(&codex.join("config.toml"), CONFIG);
    let brag = codex.join("plugins/cache/brag/brag/0.6.0");
    write(
        &brag.join(".codex-plugin/plugin.json"),
        r#"{"name":"brag","version":"0.6.0","description":"Make videos","skills":"./skills/"}"#,
    );
    write(&brag.join("skills/brag/SKILL.md"), &skill_md("brag"));
    write(&brag.join("hooks/hooks.json"), "{}");
    let unslop = codex.join("plugins/cache/heydamir/unslop/local");
    write(&unslop.join("skills/unslop/SKILL.md"), &skill_md("unslop"));
}

#[test]
fn both_clis_are_asked_at_the_same_time() {
    let inflight = Arc::new(AtomicUsize::new(0));
    let both_seen = Arc::new(AtomicUsize::new(0));
    let (i, b) = (inflight.clone(), both_seen.clone());
    let (_home, _fake, ext) = setup(move |spec| {
        i.fetch_add(1, Ordering::SeqCst);
        let start = Instant::now();
        while i.load(Ordering::SeqCst) < 2 && start.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(5));
        }
        if i.load(Ordering::SeqCst) >= 2 {
            b.fetch_add(1, Ordering::SeqCst);
        }
        Ok(if spec.program == "codex" {
            r#"{"installed":[]}"#.into()
        } else {
            "[]".into()
        })
    });
    ext.list(&ListFilter::default()).unwrap();
    assert_eq!(
        both_seen.load(Ordering::SeqCst),
        2,
        "asked one after the other"
    );
}

#[test]
fn codex_that_does_not_answer_is_read_from_its_settings() {
    let (home, _fake, ext) = setup(codex_hangs);
    codex_home_on_disk(home.path());
    let all = ext
        .list(&ListFilter {
            agent: Some(AgentKind::Codex),
            ..Default::default()
        })
        .unwrap();

    let brag = all
        .iter()
        .find(|e| e.kind == ExtensionKind::Plugin && e.name == "brag")
        .expect("brag plugin");
    assert_eq!(brag.source.as_deref(), Some("brag"));
    assert_eq!(brag.version.as_deref(), Some("0.6.0"));
    assert_eq!(brag.description, "Make videos");
    assert!(brag.enabled);
    assert_eq!(brag.runs_code, vec!["hooks"]);

    let unslop = all
        .iter()
        .find(|e| e.kind == ExtensionKind::Plugin && e.name == "unslop")
        .expect("unslop plugin");
    assert!(!unslop.enabled);
    assert_eq!(unslop.source.as_deref(), Some("heydamir"));

    assert!(all.iter().any(|e| e.kind == ExtensionKind::Skill
        && e.name == "brag"
        && e.plugin_id.as_deref() == Some(brag.id.as_str())));
    assert!(all
        .iter()
        .any(|e| e.kind == ExtensionKind::Skill && e.name == "unslop"));
    // Tables that only look like plugins, or are not plugins, are not listed.
    let plugins = all
        .iter()
        .filter(|e| e.kind == ExtensionKind::Plugin)
        .count();
    assert_eq!(plugins, 2);

    let warnings = ext.last_warnings();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("Codex did not answer"), "{warnings:?}");
    assert!(
        warnings[0].contains("read from its settings"),
        "{warnings:?}"
    );
}

#[test]
fn a_hang_is_remembered_for_a_while_and_then_forgotten() {
    let (home, fake, ext) = setup(codex_hangs);
    codex_home_on_disk(home.path());
    let memory = Duration::from_millis(600);
    let ext = ext.with_codex_fallback(Duration::from_secs(5), memory);
    // The hang is noted after `before` and before `after`, so it is remembered until some time
    // between `before + memory` and `after + memory`. Nothing here depends on how fast the
    // machine is: a check is only made where the clock proves which side of that it is on.
    let before = std::time::Instant::now();
    ext.list(&ListFilter::default()).unwrap();
    ext.list(&ListFilter::default()).unwrap();
    let after = std::time::Instant::now();
    assert_eq!(fake.count("codex plugin list"), 1, "asked again at once");
    assert!(ext.last_warnings()[0].contains("Codex did not answer"));

    // Listing during the memory must not stretch it.
    std::thread::sleep(memory / 2);
    ext.list(&ListFilter::default()).unwrap();
    if std::time::Instant::now() < before + memory {
        assert_eq!(
            fake.count("codex plugin list"),
            1,
            "asked during the memory"
        );
    }
    std::thread::sleep(
        (after + memory + Duration::from_millis(20))
            .saturating_duration_since(std::time::Instant::now()),
    );
    ext.list(&ListFilter::default()).unwrap();
    assert_eq!(fake.count("codex plugin list"), 2, "never asked again");
}

#[test]
fn a_change_through_the_cli_clears_the_memory_of_a_hang() {
    let (home, fake, ext) = setup(|spec| {
        if spec.program == "codex" && spec.args.get(1).map(String::as_str) == Some("list") {
            Err(RunError::Timeout)
        } else if spec.program == "codex" {
            Ok(r#"{"outcome":"ok"}"#.into())
        } else {
            Ok("[]".into())
        }
    });
    codex_home_on_disk(home.path());
    ext.list(&ListFilter::default()).unwrap();
    ext.list(&ListFilter::default()).unwrap();
    assert_eq!(fake.count("codex plugin list"), 1);

    let _ = ext.install(AgentKind::Codex, "brag", "brag");
    let asked_after_install = fake.count("codex plugin list");
    assert!(asked_after_install >= 2, "install did not clear the memory");
}

#[test]
fn nothing_is_said_when_both_answer_and_a_missing_cli_is_named() {
    let (_home, _fake, ext) = setup(|spec| {
        Ok(if spec.program == "codex" {
            r#"{"installed":[]}"#.into()
        } else {
            "[]".into()
        })
    });
    ext.list(&ListFilter::default()).unwrap();
    assert!(ext.last_warnings().is_empty());

    let (_home, _fake, ext) = setup(|spec| {
        if spec.program == "claude" {
            Err(RunError::Spawn("claude".into()))
        } else {
            Ok(r#"{"installed":[]}"#.into())
        }
    });
    ext.list(&ListFilter::default()).unwrap();
    let warnings = ext.last_warnings();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("Claude Code"), "{warnings:?}");
    assert!(warnings[0].contains("plugins are missing"), "{warnings:?}");
}

#[test]
fn codex_that_fails_and_has_no_settings_is_an_error_and_a_warning() {
    let (_home, _fake, ext) = setup(codex_hangs);
    let result = ext.list(&ListFilter {
        agent: Some(AgentKind::Codex),
        ..Default::default()
    });
    assert!(result.is_err());
    assert!(!ext.last_warnings().is_empty());
}

#[test]
fn skills_come_from_the_folders_the_plugin_manifest_names() {
    let tmp = tempfile::tempdir().unwrap();
    let install = tmp.path().join("cache/ui");
    write(
        &install.join(".claude-plugin/plugin.json"),
        r#"{"name":"ui","skills":["./.claude/skills/","./one-skill","../outside"]}"#,
    );
    write(&install.join(".claude/skills/a/SKILL.md"), &skill_md("a"));
    write(&install.join(".claude/skills/b/SKILL.md"), &skill_md("b"));
    write(&install.join("one-skill/SKILL.md"), &skill_md("single"));
    write(&install.join("skills/c/SKILL.md"), &skill_md("c"));
    write(&tmp.path().join("cache/outside/x/SKILL.md"), &skill_md("x"));
    let plugins =
        json!([{"id":"ui@m","version":"1","scope":"user","enabled":true,"installPath":install}])
            .to_string();
    let (_home, _fake, ext) = setup(move |spec| {
        Ok(if spec.program == "codex" {
            r#"{"installed":[]}"#.into()
        } else {
            plugins.clone()
        })
    });
    let mut names: Vec<String> = ext
        .list(&ListFilter::default())
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == ExtensionKind::Skill)
        .map(|e| e.name)
        .collect();
    names.sort();
    assert_eq!(names, vec!["a", "b", "c", "single"]);
}

fn quiet_clis(spec: &CommandSpec) -> Result<String, RunError> {
    Ok(if spec.program == "codex" {
        r#"{"installed":[]}"#.into()
    } else {
        "[]".into()
    })
}

#[test]
fn skills_inside_a_container_folder_are_listed_as_they_are_and_cannot_be_changed() {
    let (home, _fake, ext) = setup(quiet_clis);
    let skills = home.path().join(".claude/skills");
    write(&skills.join("own/SKILL.md"), &skill_md("own"));
    write(
        &skills.join("synced/org/morning/SKILL.md"),
        &skill_md("morning"),
    );
    write(&skills.join("synced/org/pdf/SKILL.md"), &skill_md("pdf"));
    write(
        &skills.join("synced/org/.staging/hidden/SKILL.md"),
        &skill_md("hidden"),
    );
    write(&skills.join("synced/.bucket-x"), "");
    fs::create_dir_all(skills.join("hollow/sub")).unwrap();
    let outside = tempfile::tempdir().unwrap();
    write(&outside.path().join("evil/SKILL.md"), &skill_md("evil"));
    std::os::unix::fs::symlink(outside.path().join("evil"), skills.join("synced/org/link"))
        .unwrap();
    std::os::unix::fs::symlink(outside.path(), skills.join("synced/linked-container")).unwrap();
    // Deeper than a container of containers is not searched.
    write(
        &skills.join("synced/a/b/c/d/SKILL.md"),
        &skill_md("toodeep"),
    );

    let all = ext.list(&ListFilter::default()).unwrap();
    let skill = |name: &str| {
        all.iter().find(|e| {
            e.kind == ExtensionKind::Skill && e.agent == AgentKind::Claude && e.name == name
        })
    };
    for name in ["morning", "pdf"] {
        let s = skill(name).unwrap_or_else(|| panic!("{name} missing"));
        assert!(!s.can_remove && !s.can_toggle, "{name}");
    }
    assert!(skill("own").unwrap().can_remove);
    assert!(skill("synced").is_none(), "the container itself is listed");
    for name in ["hidden", "evil", "toodeep"] {
        assert!(skill(name).is_none(), "{name} was listed");
    }
    let hollow = skill("hollow").expect("an empty folder stays listed as broken");
    assert!(
        hollow.description.starts_with('['),
        "{}",
        hollow.description
    );

    let pdf = skill("pdf").unwrap();
    let err = ext.remove(&pdf.id).unwrap_err();
    assert!(matches!(err, ExtensionsError::Unsupported(_)), "{err:?}");
}

const AVAILABLE_CLAUDE: &str = r#"{"installed":[],"available":[{"pluginId":"p@m","name":"p","marketplaceName":"m","version":"1"}]}"#;

fn codex_hangs_claude_has_catalog(spec: &CommandSpec) -> Result<String, RunError> {
    if spec.program == "codex" {
        Err(RunError::Timeout)
    } else if spec.args.get(1).map(String::as_str) == Some("marketplace") {
        Ok(r#"[{"name":"m","source":"github","repo":"o/r"}]"#.into())
    } else {
        Ok(AVAILABLE_CLAUDE.into())
    }
}

#[test]
fn available_and_marketplaces_ask_both_at_once_and_a_codex_hang_is_only_a_warning() {
    let (_home, fake, ext) = setup(codex_hangs_claude_has_catalog);
    let started = Instant::now();
    let found = ext.available(None, None).unwrap();
    assert_eq!(found.len(), 1);
    assert!(ext.last_warnings()[0].contains("Codex did not answer"));

    let marketplaces = ext.marketplaces().unwrap();
    assert!(marketplaces.iter().all(|m| m.agent == AgentKind::Claude));
    assert!(!marketplaces.is_empty());
    assert!(ext.last_warnings()[0].contains("Codex did not answer"));
    assert!(started.elapsed() < Duration::from_secs(5));
    // One question was enough: the hang is remembered across all three kinds of listing.
    assert_eq!(fake.count("codex"), 1, "{:?}", fake.calls.lock().unwrap());

    // Asking only Codex has nothing else to give.
    assert!(ext.available(Some(AgentKind::Codex), None).is_err());
}

#[test]
fn available_asks_both_clis_at_the_same_time() {
    let inflight = Arc::new(AtomicUsize::new(0));
    let both_seen = Arc::new(AtomicUsize::new(0));
    let (i, b) = (inflight.clone(), both_seen.clone());
    let (_home, _fake, ext) = setup(move |spec| {
        if spec.args.get(1).map(String::as_str) == Some("marketplace") {
            return Ok(r#"{"marketplaces":[]}"#.into());
        }
        i.fetch_add(1, Ordering::SeqCst);
        let start = Instant::now();
        while i.load(Ordering::SeqCst) < 2 && start.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(5));
        }
        if i.load(Ordering::SeqCst) >= 2 {
            b.fetch_add(1, Ordering::SeqCst);
        }
        Ok(r#"{"installed":[],"available":[]}"#.into())
    });
    ext.available(None, None).unwrap();
    assert_eq!(
        both_seen.load(Ordering::SeqCst),
        2,
        "asked one after the other"
    );
}

#[test]
fn a_named_kind_without_skills_is_refused_and_no_program_is_run() {
    let (_home, fake, ext) = setup(|_| Ok(String::new()));
    let kind = AgentKind::Opencode;
    let filter = ListFilter {
        agent: Some(kind),
        ..Default::default()
    };
    let refused = [
        ext.list(&filter).map(|_| ()),
        ext.available(Some(kind), None).map(|_| ()),
        ext.install(kind, "demo", "labmkt").map(|_| ()),
        ext.add_marketplace(kind, "owner/repo").map(|_| ()),
        ext.remove_marketplace(kind, "labmkt"),
        ext.runs_code_preview(kind, "demo", "labmkt").map(|_| ()),
        ext.get("opencode:skill:user:-:demo").map(|_| ()),
    ];
    for (at, result) in refused.into_iter().enumerate() {
        let why = result.unwrap_err().to_string();
        assert!(why.contains("OpenCode has no skills"), "{at}: {why}");
    }
    assert!(ext.list_with_warnings(&filter).extensions.is_empty());
    assert!(fake.calls.lock().unwrap().is_empty());
}
