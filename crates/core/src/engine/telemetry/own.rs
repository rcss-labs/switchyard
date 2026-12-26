//! Whether Claude Code and Codex send their own telemetry, so that Switchyard leaves that out.

// The task of this file and the sender's task remove this.
#![allow(dead_code)]

use super::Leaves;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use switchyard_proto::{AgentKind, OWN_LEAVE, OWN_SEND};
use switchyard_runner::programs::ProgramFinder;

/// What was found about one tool.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Finding {
    pub sends_itself: bool,
    /// The file or "the environment" and the key, never a value.
    pub why: String,
    pub leaves: Leaves,
}

/// Files larger than this are not read: "1 MB" of the spec, in bytes.
const MAX_FILE_BYTES: u64 = 1_000_000;

/// The finding of a tool whose file cannot be used: it is taken as not sending.
fn not_sending(why: &str) -> Finding {
    Finding {
        sends_itself: false,
        why: why.to_string(),
        leaves: Leaves::default(),
    }
}

/// Where a setting of the Claude Code settings file or Core's environment came from.
fn claude_setting<'a>(
    name: &str,
    file: &'a BTreeMap<String, String>,
    env: &'a BTreeMap<String, String>,
) -> Option<(&'a str, &'static str)> {
    if let Some(value) = file.get(name) {
        return Some((value.as_str(), "settings.json"));
    }
    env.get(name)
        .map(|value| (value.as_str(), "the environment"))
}

/// True when the value names at least one exporter: an entry of the comma list that is not
/// empty and not `none`.
fn names_an_exporter(value: &str) -> bool {
    value
        .split(',')
        .map(str::trim)
        .any(|entry| !entry.is_empty() && entry != "none")
}

/// From `~/.claude/settings.json` (its `env`) and Core's own environment, which decides alone
/// when the file cannot be used: Claude Code gets the environment in any case.
pub(crate) fn claude(settings_json: Option<&str>, env: &BTreeMap<String, String>) -> Finding {
    let (settings, unusable) = match settings_json.map(serde_json::from_str::<serde_json::Value>) {
        Some(Ok(settings)) => (settings, None),
        Some(Err(_)) => (Default::default(), Some("settings.json does not parse")),
        None => (
            Default::default(),
            Some("settings.json is missing, over 1 MB or unreadable"),
        ),
    };
    let file: BTreeMap<String, String> = settings
        .get("env")
        .and_then(|value| value.as_object())
        .map(|entries| {
            entries
                .iter()
                .filter_map(|(name, value)| match value {
                    serde_json::Value::String(text) => Some((name.clone(), text.clone())),
                    serde_json::Value::Bool(flag) => Some((name.clone(), flag.to_string())),
                    serde_json::Value::Number(number) => Some((name.clone(), number.to_string())),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();

    let switch = claude_setting("CLAUDE_CODE_ENABLE_TELEMETRY", &file, env);
    let switched_on = matches!(switch, Some((value, _)) if value == "1" || value == "true");
    if !switched_on {
        return not_sending(unusable.unwrap_or(
            "neither settings.json nor the environment switches CLAUDE_CODE_ENABLE_TELEMETRY on",
        ));
    }
    let metrics = claude_setting("OTEL_METRICS_EXPORTER", &file, env)
        .filter(|(value, _)| names_an_exporter(value));
    let logs = claude_setting("OTEL_LOGS_EXPORTER", &file, env)
        .filter(|(value, _)| names_an_exporter(value));
    if metrics.is_none() && logs.is_none() {
        return not_sending("no exporter is named in OTEL_METRICS_EXPORTER or OTEL_LOGS_EXPORTER");
    }

    let mut parts = vec![format!(
        "{} sets CLAUDE_CODE_ENABLE_TELEMETRY",
        switch
            .map(|(_, origin)| origin)
            .unwrap_or("the environment")
    )];
    let mut leaves = Leaves::default();
    if let Some((_, origin)) = metrics {
        leaves.tokens = true;
        leaves.cost = true;
        parts.push(format!("{origin} sets OTEL_METRICS_EXPORTER"));
    }
    if let Some((_, origin)) = logs {
        leaves.tool_calls = true;
        leaves.subagents = true;
        parts.push(format!("{origin} sets OTEL_LOGS_EXPORTER"));
    }
    Finding {
        sends_itself: true,
        why: parts.join("; "),
        leaves,
    }
}

/// From `[otel]` of `~/.codex/config.toml`.
pub(crate) fn codex(config_toml: Option<&str>) -> Finding {
    let Some(text) = config_toml else {
        return not_sending("config.toml is missing, over 1 MB or unreadable");
    };
    let Ok(config) = toml::from_str::<toml::Table>(text) else {
        return not_sending("config.toml does not parse");
    };
    let names = match config.get("otel").and_then(|otel| otel.get("exporter")) {
        Some(toml::Value::String(name)) => names_an_exporter(name),
        Some(toml::Value::Table(exporters)) => !exporters.is_empty(),
        Some(_) => true,
        None => false,
    };
    if !names {
        return not_sending("config.toml does not name [otel] exporter");
    }
    Finding {
        sends_itself: true,
        why: "config.toml names [otel] exporter".to_string(),
        leaves: Leaves {
            tokens: true,
            tool_calls: true,
            ..Leaves::default()
        },
    }
}

/// The finding after the owner's overrule, a word of `TelemetryOwn`. `agent` says what "leave"
/// means: cost and subagents only for Claude Code.
pub(crate) fn decide(agent: AgentKind, found: Finding, overrule: &str) -> Finding {
    let leaves = match overrule {
        OWN_SEND => Leaves::default(),
        // Not a match: a further kind of agent leaves nothing until it has a line here.
        OWN_LEAVE if agent == AgentKind::Claude => Leaves {
            tokens: true,
            cost: true,
            tool_calls: true,
            subagents: true,
        },
        OWN_LEAVE if agent == AgentKind::Codex => Leaves {
            tokens: true,
            tool_calls: true,
            ..Leaves::default()
        },
        OWN_LEAVE => Leaves::default(),
        _ => return found,
    };
    Finding { leaves, ..found }
}

/// Reads the two files where `programs` says the tools keep their things: Claude Code's
/// finding, then Codex's.
pub(crate) fn look(
    home: &Path,
    programs: &ProgramFinder,
    env: &BTreeMap<String, String>,
) -> [Finding; 2] {
    let claude_settings = read_capped(&programs.claude_home(home).join("settings.json"));
    let codex_config = read_capped(&programs.codex_home(home).join("config.toml"));
    [
        claude(claude_settings.as_deref(), env),
        codex(codex_config.as_deref()),
    ]
}

/// The file's text, or `None` when it is missing, larger than [`MAX_FILE_BYTES`] or not UTF-8.
fn read_capped(path: &Path) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return None;
    }
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use switchyard_proto::OWN_AUTO;

    fn env(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn settings(pairs: &[(&str, &str)]) -> String {
        let entries: Vec<String> = pairs
            .iter()
            .map(|(k, v)| format!("\"{k}\": \"{v}\""))
            .collect();
        format!("{{\"env\": {{{}}}}}", entries.join(", "))
    }

    fn all_of_claude() -> Leaves {
        Leaves {
            tokens: true,
            cost: true,
            tool_calls: true,
            subagents: true,
        }
    }

    #[test]
    fn claude_with_a_metrics_exporter_leaves_tokens_and_cost() {
        let text = settings(&[
            ("CLAUDE_CODE_ENABLE_TELEMETRY", "1"),
            ("OTEL_METRICS_EXPORTER", "otlp"),
        ]);
        let found = claude(Some(&text), &BTreeMap::new());
        assert!(found.sends_itself);
        assert_eq!(
            found.leaves,
            Leaves {
                tokens: true,
                cost: true,
                ..Default::default()
            }
        );
    }

    #[test]
    fn claude_with_a_logs_exporter_leaves_tool_calls() {
        let text = settings(&[
            ("CLAUDE_CODE_ENABLE_TELEMETRY", "true"),
            ("OTEL_LOGS_EXPORTER", "otlp"),
        ]);
        let found = claude(Some(&text), &BTreeMap::new());
        assert!(found.sends_itself);
        assert_eq!(
            found.leaves,
            Leaves {
                tool_calls: true,
                subagents: true,
                ..Default::default()
            }
        );
    }

    #[test]
    fn claude_switched_on_without_an_exporter_sends_nothing_itself() {
        let on_alone = settings(&[("CLAUDE_CODE_ENABLE_TELEMETRY", "1")]);
        let none_listed = settings(&[
            ("CLAUDE_CODE_ENABLE_TELEMETRY", "1"),
            ("OTEL_METRICS_EXPORTER", "none, "),
        ]);
        for text in [on_alone, none_listed] {
            let found = claude(Some(&text), &BTreeMap::new());
            assert!(!found.sends_itself);
            assert_eq!(found.leaves, Leaves::default());
        }
    }

    #[test]
    fn the_settings_file_wins_over_the_environment() {
        let core = env(&[
            ("CLAUDE_CODE_ENABLE_TELEMETRY", "1"),
            ("OTEL_METRICS_EXPORTER", "otlp"),
        ]);
        let says_none = settings(&[
            ("OTEL_METRICS_EXPORTER", "none"),
            ("OTEL_LOGS_EXPORTER", "otlp"),
        ]);
        let found = claude(Some(&says_none), &core);
        assert!(found.sends_itself);
        assert_eq!(
            found.leaves,
            Leaves {
                tool_calls: true,
                subagents: true,
                ..Default::default()
            }
        );

        let switched_off = settings(&[("CLAUDE_CODE_ENABLE_TELEMETRY", "0")]);
        assert!(!claude(Some(&switched_off), &core).sends_itself);
    }

    #[test]
    fn codex_with_an_exporter_leaves_tokens_and_tool_calls_but_not_cost() {
        let text = "[otel]\nexporter = \"otlp-http\"\n";
        let table = "[otel]\nexporter = { otlp-http = { endpoint = \"http://localhost:4318\" } }\n";
        for config in [text, table] {
            let found = codex(Some(config));
            assert!(found.sends_itself);
            assert_eq!(
                found.leaves,
                Leaves {
                    tokens: true,
                    tool_calls: true,
                    ..Default::default()
                }
            );
        }
    }

    #[test]
    fn codex_with_none_or_without_the_section_sends_nothing_itself() {
        let none = "[otel]\nexporter = \"none\"\n";
        let no_section = "model = \"gpt\"\n";
        let empty_section = "[otel]\n";
        for config in [none, no_section, empty_section] {
            let found = codex(Some(config));
            assert!(!found.sends_itself);
            assert_eq!(found.leaves, Leaves::default());
        }
    }

    #[test]
    fn without_a_usable_file_the_environment_decides() {
        let env = env(&[
            ("CLAUDE_CODE_ENABLE_TELEMETRY", "1"),
            ("OTEL_METRICS_EXPORTER", "otlp"),
        ]);
        for file in [None, Some("{ not json")] {
            let found = claude(file, &env);
            assert!(found.sends_itself, "{file:?}");
            assert!(found.leaves.tokens && found.leaves.cost, "{file:?}");
            assert!(!found.leaves.tool_calls, "{file:?}");
        }
    }

    #[test]
    fn a_broken_file_is_not_sending() {
        let claude_found = claude(Some("{ not json"), &BTreeMap::new());
        assert!(!claude_found.sends_itself);
        assert!(claude_found.why.contains("does not parse"));
        let codex_found = codex(Some("[otel\nexporter ="));
        assert!(!codex_found.sends_itself);
        assert!(!codex_found.why.is_empty());
        assert!(!claude(None, &BTreeMap::new()).sends_itself);
        assert!(!codex(None).sends_itself);
    }

    #[test]
    fn the_overrule_wins_both_ways() {
        let sending = claude(
            Some(&settings(&[
                ("CLAUDE_CODE_ENABLE_TELEMETRY", "1"),
                ("OTEL_METRICS_EXPORTER", "otlp"),
            ])),
            &BTreeMap::new(),
        );
        let sent = decide(AgentKind::Claude, sending.clone(), OWN_SEND);
        assert_eq!(sent.leaves, Leaves::default());
        assert_eq!(sent.sends_itself, sending.sends_itself);
        assert_eq!(sent.why, sending.why);

        let quiet = claude(None, &BTreeMap::new());
        let left = decide(AgentKind::Claude, quiet.clone(), OWN_LEAVE);
        assert_eq!(left.leaves, all_of_claude());
        assert_eq!(left.sends_itself, quiet.sends_itself);

        let codex_left = decide(AgentKind::Codex, codex(None), OWN_LEAVE);
        assert_eq!(
            codex_left.leaves,
            Leaves {
                tokens: true,
                tool_calls: true,
                ..Default::default()
            }
        );

        assert_eq!(
            decide(AgentKind::Claude, sending.clone(), OWN_AUTO),
            sending
        );
        assert_eq!(decide(AgentKind::Claude, sending.clone(), "ask"), sending);
    }

    #[test]
    fn why_holds_no_value_of_the_file() {
        let text = settings(&[
            ("CLAUDE_CODE_ENABLE_TELEMETRY", "1"),
            ("OTEL_METRICS_EXPORTER", "secretmarker123"),
        ]);
        let found = claude(Some(&text), &BTreeMap::new());
        assert!(found.sends_itself);
        assert!(found.why.contains("settings.json"));
        assert!(found.why.contains("OTEL_METRICS_EXPORTER"));
        assert!(!found.why.contains("secretmarker123"));

        let config = "[otel]\nexporter = { secretmarker456 = { endpoint = \"x\" } }\n";
        let codex_found = codex(Some(config));
        assert!(codex_found.sends_itself);
        assert!(codex_found.why.contains("config.toml"));
        assert!(!codex_found.why.contains("secretmarker456"));
    }

    #[test]
    fn look_reads_the_homes_of_the_tools() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join(".claude")).unwrap();
        std::fs::create_dir_all(home.path().join(".codex")).unwrap();
        std::fs::write(
            home.path().join(".claude/settings.json"),
            settings(&[
                ("CLAUDE_CODE_ENABLE_TELEMETRY", "1"),
                ("OTEL_METRICS_EXPORTER", "otlp"),
            ]),
        )
        .unwrap();
        std::fs::write(
            home.path().join(".codex/config.toml"),
            "[otel]\nexporter = \"otlp-http\"\n",
        )
        .unwrap();
        let programs = ProgramFinder::new(home.path(), None, OsString::from("/usr/bin:/bin"));

        let [claude_found, codex_found] = look(home.path(), &programs, &BTreeMap::new());
        assert!(claude_found.sends_itself);
        assert!(codex_found.sends_itself);
    }

    #[test]
    fn a_file_over_one_megabyte_is_not_read() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join(".claude")).unwrap();
        let big = "x".repeat(1_000_001);
        std::fs::write(home.path().join(".claude/settings.json"), big).unwrap();
        let programs = ProgramFinder::new(home.path(), None, OsString::from("/usr/bin:/bin"));

        let [claude_found, _] = look(home.path(), &programs, &BTreeMap::new());
        assert!(!claude_found.sends_itself);
        assert!(claude_found.why.contains("1 MB"));
    }
}
