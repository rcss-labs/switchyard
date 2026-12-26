//! The tools and subagent types that Claude Code and Codex ship. Only these names leave
//! without the switch `custom_tools`; one that begins with `mcp__` is never among them.
//!
//! Read on 2026-12-26. A name that is missing here only leaves as `custom`.

/// Claude Code: the table of <https://code.claude.com/docs/en/tools-reference>, then names of
/// earlier versions.
pub(super) const CLAUDE_TOOLS: &[&str] = &[
    "Agent",
    "Artifact",
    "AskUserQuestion",
    "Bash",
    "CodeHost",
    "CronCreate",
    "CronDelete",
    "CronList",
    "Edit",
    "EndConversation",
    "EnterPlanMode",
    "EnterWorktree",
    "ExitPlanMode",
    "ExitWorktree",
    "Glob",
    "Grep",
    "ListAgents",
    "ListConnectors",
    "ListMcpResourcesTool",
    "ListPlugins",
    "ListSkills",
    "LSP",
    "McpEvents",
    "Monitor",
    "NotebookEdit",
    "PowerShell",
    "propose_skills",
    "PushNotification",
    "Read",
    "ReadMcpResourceTool",
    "ReadNotifications",
    "RemoteTrigger",
    "REPL",
    "ReportFindings",
    "ScheduleWakeup",
    "SearchMcpRegistry",
    "SearchPlugins",
    "SearchSkills",
    "SendFeedback",
    "SendMessage",
    "SendUserFile",
    "ShareOnboardingGuide",
    "Skill",
    "SubagentHandback",
    "SuggestConnectors",
    "SuggestPluginInstall",
    "SuggestSkills",
    "TaskCreate",
    "TaskGet",
    "TaskList",
    "TaskOutput",
    "TaskStop",
    "TaskUpdate",
    "TodoWrite",
    "ToolSearch",
    "WaitForMcpServers",
    "WebFetch",
    "WebSearch",
    "Workflow",
    "Write",
    "Task",
    "MultiEdit",
    "NotebookRead",
    "LS",
    "BashOutput",
    "KillBash",
    "KillShell",
    "SlashCommand",
];

/// Codex: what its hooks report (<https://learn.chatgpt.com/docs/hooks>: `Bash`,
/// `apply_patch`, functions by their name). That page lists no full set; the other names are
/// those of its functions that this repository and public descriptions of its source know.
pub(super) const CODEX_TOOLS: &[&str] = &[
    "apply_patch",
    "update_plan",
    "view_image",
    "web_search",
    "exec_command",
    "write_stdin",
    "shell",
    "shell_command",
    "local_shell",
    "spawn_agent",
    "send_input",
    "send_message",
    "followup_task",
    "resume_agent",
    "wait_agent",
    "close_agent",
    "interrupt_agent",
    "list_agents",
    "request_user_input",
    "request_permissions",
    "list_mcp_resources",
    "list_mcp_resource_templates",
    "read_mcp_resource",
    "tool_search",
];

/// Claude Code: <https://code.claude.com/docs/en/sub-agents>. Codex:
/// <https://learn.chatgpt.com/docs/agent-configuration/subagents>, and `monitor` and `awaiter`
/// of its other versions.
pub(super) const SUBAGENTS: &[&str] = &[
    "Explore",
    "Plan",
    "general-purpose",
    "claude",
    "statusline-setup",
    "claude-code-guide",
    "web-fetch",
    "fork",
    "default",
    "worker",
    "explorer",
    "monitor",
    "awaiter",
];

/// A name that an MCP server gave.
fn is_mcp(name: &str) -> bool {
    name.starts_with("mcp__")
}

pub(crate) fn is_tool(name: &str) -> bool {
    !is_mcp(name) && (CLAUDE_TOOLS.contains(&name) || CODEX_TOOLS.contains(&name))
}

pub(crate) fn is_subagent(name: &str) -> bool {
    !is_mcp(name) && SUBAGENTS.contains(&name)
}
