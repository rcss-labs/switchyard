//! The check of OpenCode on a host (`hosts.check`): its version, and the names of the providers
//! that are connected. OpenCode is asked, its files are never read; a key is in no answer.

use crate::check::run_limited;
use crate::programs::ProgramFinder;
use serde_json::Value;
use std::path::Path;
use std::time::Duration;
use switchyard_proto::{AgentKind, CliCheck};

/// Each of the two asks is cut off after this long, whatever the caller allows.
const EACH: Duration = Duration::from_secs(5);
/// The major version Switchyard is tried with.
const TRIED: u32 = 2;

/// `--standalone` keeps OpenCode from leaving a background service running.
const LOGINS: &[&str] = &["auth", "list", "--format", "json", "--standalone"];

pub(crate) fn check(path: &Path, programs: &ProgramFinder, limit: Duration) -> CliCheck {
    let limit = limit.min(EACH);
    let path_var = programs.path_for(path);
    let version = run_limited(path, &["--version"], &path_var, limit)
        .filter(|f| f.status.success())
        .and_then(|f| version_number(&f.stdout));
    let providers = run_limited(path, LOGINS, &path_var, limit)
        .filter(|f| f.status.success())
        .and_then(|f| provider_names(&f.stdout));
    let (too_old, problem) = match version.as_deref().and_then(major) {
        None => (None, Some("opencode did not answer --version.".to_string())),
        Some(m) if m < TRIED => (
            Some(true),
            Some(format!(
                "This is OpenCode {m}. Switchyard needs OpenCode {TRIED}."
            )),
        ),
        Some(m) if m > TRIED => (
            None,
            Some(format!(
                "Tried with OpenCode {TRIED}. This is {m}; some of its state may be missing."
            )),
        ),
        Some(_) => (None, None),
    };
    CliCheck {
        agent: AgentKind::Opencode,
        found: true,
        path: Some(path.to_string_lossy().into_owned()),
        version,
        logged_in: None,
        problem,
        providers,
        too_old,
    }
}

/// The first number of the output: `opencode v2.6.7` gives `2.6.7`.
fn version_number(text: &str) -> Option<String> {
    let word = text
        .split_whitespace()
        .find(|w| w.contains(|c: char| c.is_ascii_digit()))?;
    let start = word.find(|c: char| c.is_ascii_digit())?;
    let number: String = word[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let number = number.trim_end_matches('.');
    (!number.is_empty()).then(|| number.to_owned())
}

fn major(version: &str) -> Option<u32> {
    version.split('.').next()?.parse().ok()
}

/// The `id` of each entry of the list, and nothing else of it.
fn provider_names(output: &str) -> Option<Vec<String>> {
    let list: Value = serde_json::from_str(output.trim()).ok()?;
    Some(
        list.as_array()?
            .iter()
            .filter_map(|entry| entry.get("id")?.as_str().map(str::to_owned))
            .collect(),
    )
}
