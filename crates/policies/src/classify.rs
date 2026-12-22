//! Maps a tool call to the capabilities it needs.

use std::path::PathBuf;

use serde_json::Value;
use switchyard_proto::model::{Capability, PolicyProfile};
use switchyard_proto::rpc::HookCheck;

use crate::engine::Engine;

/// Everything the classifier needs to know about the session.
#[derive(Debug, Clone)]
pub struct Context {
    pub workspace_root: PathBuf,
    /// The branch this session owns, if it has one.
    pub own_branch: Option<String>,
    pub profile: PolicyProfile,
    /// Extra directories treated as inside the workspace (for example a per-session TMPDIR).
    pub extra_writable_roots: Vec<PathBuf>,
    /// The origin URL Core recorded when it created the workspace. When set, a push is trusted
    /// only if the repository's `origin` still has this URL (an agent can rewrite the config).
    pub origin_url: Option<String>,
    /// Real locations of links inside `~/.claude` and `~/.codex`, resolved by the caller
    /// (`protected_link_targets`). They are guarded like the lexical locations.
    pub protected_links: Vec<PathBuf>,
    /// Folders the owner opened for this session (`Session.extra_folders`), already checked by
    /// the caller. Writes there count as inside the workspace; the files that protect the
    /// workspace (`.git/hooks`, `.claude`, `.codex`, `.mcp.json`, ...) protect them in the same
    /// way. A folder that is a link now is ignored.
    pub opened_folders: Vec<PathBuf>,
}

impl Context {
    pub fn new(
        workspace_root: PathBuf,
        own_branch: Option<String>,
        profile: PolicyProfile,
    ) -> Self {
        Context {
            workspace_root,
            own_branch,
            profile,
            extra_writable_roots: Vec::new(),
            origin_url: None,
            protected_links: Vec::new(),
            opened_folders: Vec::new(),
        }
    }
}

/// A floor on the verdict that no rule or override can lower.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Floor {
    /// Only what the profile says.
    None,
    /// At least `ask`; only a grant for exactly this detail lifts it.
    Ask,
    /// At least `ask`, every time: a decision for the session does not lift it, only a grant
    /// that is used up by one call does.
    AskAlways,
    /// Always `block`, whatever the profile, overrides or grants say.
    Block,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Classified {
    pub capability: Capability,
    pub detail: String,
    pub floor: Floor,
    /// The one host this item would open, when it is a network request to a plain host name.
    /// Carried as data; approvals open exactly this and never parse it out of `detail`.
    pub host: Option<String>,
    /// For the ask "write outside workspace": the resolved path that would be written. Carried as
    /// data so the folder an approval could open is never parsed out of `detail`.
    pub outside_write: Option<PathBuf>,
}

pub fn classify(check: &HookCheck, ctx: &Context) -> Vec<Classified> {
    judged(check, ctx).finish()
}

fn judged<'a>(check: &HookCheck, ctx: &'a Context) -> Engine<'a> {
    let mut engine = Engine::new(ctx, check.cwd.as_deref());
    let input = &check.tool_input;
    let tool = check.tool_name.as_str();
    match tool {
        "Bash" | "Monitor" | "exec_command" | "shell" | "shell_command" | "local_shell"
        | "container.exec" | "unified_exec" => engine.shell_tool(input),
        "PowerShell" => engine.ask(
            Capability::LocalCommands,
            "PowerShell commands are not analysed",
        ),
        "Write" | "Edit" | "MultiEdit" | "NotebookEdit" | "str_replace_editor" => {
            let key = if tool == "NotebookEdit" {
                "notebook_path"
            } else {
                "file_path"
            };
            match str_field(input, &[key, "path", "file_path"]) {
                Some(p) => engine.file_access(&p, true, true),
                None => engine.ask(
                    Capability::LocalCommands,
                    &format!("{tool} without a file path"),
                ),
            }
        }
        "Read" | "LS" | "view_image" => match str_field(input, &["file_path", "path"]) {
            Some(p) => engine.file_access(&p, false, true),
            None if tool == "LS" => engine.file_access(".", false, true),
            None => engine.ask(Capability::LocalCommands, &format!("{tool} without a path")),
        },
        "Glob" | "Grep" => engine.search_tool(tool, input),
        "apply_patch" => engine.apply_patch(input),
        "WebFetch" => engine.web_fetch(input),
        "WebSearch" | "web_search" => engine.allow(Capability::LocalCommands, "web search"),
        "write_stdin" => engine.ask(Capability::LocalCommands, "input to a running process"),
        "request_permissions" => {
            engine.ask(Capability::LocalCommands, "permission escalation request")
        }
        "TodoWrite"
        | "TaskCreate"
        | "TaskUpdate"
        | "TaskList"
        | "TaskGet"
        | "TaskOutput"
        | "TaskStop"
        | "ExitPlanMode"
        | "EnterPlanMode"
        | "AskUserQuestion"
        | "ToolSearch"
        | "BashOutput"
        | "KillShell"
        | "KillBash"
        | "update_plan"
        | "Agent"
        | "Task"
        | "Skill"
        | "ListMcpResourcesTool"
        | "ReadMcpResourceTool" => engine.allow(Capability::LocalCommands, tool),
        t if t.starts_with("mcp__") => engine.mcp_tool(t, input),
        other => engine.ask(Capability::LocalCommands, &format!("unknown tool {other}")),
    }
    engine
}

/// Everything the call writes, as far as the call shows it, really lies in folders the owner opened
/// and outside `own`, Switchyard's own places. False when nothing is written, or when a place
/// cannot be told from the call.
pub fn writes_only_in_opened(check: &HookCheck, ctx: &Context, own: &[PathBuf]) -> bool {
    let engine = judged(check, ctx);
    let own: Vec<PathBuf> = own.iter().map(|p| crate::paths::resolve(p)).collect();
    !engine.writes_unknown
        && !engine.writes.is_empty()
        && engine.writes.iter().all(|p| {
            let spelled = [p.clone(), crate::paths::on_disk(p)];
            engine.in_opened_folder(p) && !spelled.iter().any(|p| crate::paths::is_within(p, &own))
        })
}

fn str_field(input: &Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|k| input.get(*k).and_then(Value::as_str))
        .map(str::to_string)
}

pub(crate) fn field_str(input: &Value, keys: &[&str]) -> Option<String> {
    str_field(input, keys)
}
