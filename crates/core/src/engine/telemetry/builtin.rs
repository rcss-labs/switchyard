//! The tools and subagent types that Claude Code and Codex ship. Only these names leave
//! without the switch `custom_tools`; one that begins with `mcp__` is never among them.

// The renderer's task removes this.
#![allow(dead_code)]

pub(crate) fn is_tool(_name: &str) -> bool {
    // Not built yet: no name is built in.
    false
}

pub(crate) fn is_subagent(_name: &str) -> bool {
    // Not built yet: no type is built in.
    false
}
