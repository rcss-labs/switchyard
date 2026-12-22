//! The owner's own Claude Code status line, for the agent's terminal to look like their own.

use serde_json::Value;
use std::path::Path;
use switchyard_runner::ops::SettingsFile;

/// `statusLine` of the owner's user settings. Never that of a project's files, which are in the
/// same list.
pub fn owners(files: &[SettingsFile], home: &Path) -> Option<Value> {
    let own = home.join(".claude/settings.json");
    let file = files.iter().find(|f| Path::new(&f.path) == own)?;
    let settings: Value = serde_json::from_str(file.text.as_deref()?).ok()?;
    let line = settings.get("statusLine")?;
    (line["type"] == "command" && line["command"].is_string()).then(|| line.clone())
}
