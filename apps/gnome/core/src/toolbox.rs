//! The words of the tools, the `PATH` and the variables of an agent. A value of a variable is never
//! sent to an app, so none can be shown or copied.

use crate::copies::visible;
use switchyard_proto::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tool {
    pub name: String,
    pub agent: String,
    pub terminal: String,
    pub mark: Option<String>,
}

fn found(tool: Option<&FoundTool>) -> String {
    let Some(tool) = tool else {
        return "not found".into();
    };
    let said = tool.version.as_deref().or(tool.problem.as_deref());
    format!(
        "{} \u{b7} {}",
        visible(said.unwrap_or("version not known")),
        visible(&tool.path)
    )
}

fn mark(row: &ToolRow) -> Option<String> {
    if !row.differs {
        return None;
    }
    Some(match (&row.agent, &row.terminal) {
        (None, Some(_)) => "the agent does not find it".into(),
        (Some(_), None) => "only the agent finds it".into(),
        (Some(agent), Some(terminal)) => {
            let mut how = vec![];
            if let (Some(a), Some(t)) = (&agent.version, &terminal.version) {
                if a != t {
                    how.push("another version");
                }
            }
            if agent.path != terminal.path {
                how.push("another path");
            }
            match how.is_empty() {
                true => "differs".into(),
                false => how.join(", "),
            }
        }
        (None, None) => "differs".into(),
    })
}

pub fn tools(toolbox: &Toolbox) -> Vec<Tool> {
    let mut tools: Vec<Tool> = toolbox
        .tools
        .iter()
        .map(|row| Tool {
            name: visible(&row.name),
            agent: found(row.agent.as_ref()),
            terminal: found(row.terminal.as_ref()),
            mark: mark(row),
        })
        .collect();
    // Those that differ are what the owner came for.
    tools.sort_by_key(|tool| tool.mark.is_none());
    tools
}

pub fn path_differs(toolbox: &Toolbox) -> bool {
    toolbox.path.agent != toolbox.path.terminal
}

/// The agent's `PATH` entry by entry, then what only the terminal has.
pub fn path(toolbox: &Toolbox) -> Vec<String> {
    let ToolboxPath { agent, terminal } = &toolbox.path;
    let agents = agent.iter().map(|entry| match terminal.contains(entry) {
        true => visible(entry),
        false => format!("{}  (only the agent)", visible(entry)),
    });
    let only_terminal = terminal
        .iter()
        .filter(|entry| !agent.contains(entry))
        .map(|entry| format!("{}  (only in your terminal)", visible(entry)));
    agents.chain(only_terminal).collect()
}

/// Each variable's name and where it comes from.
pub fn variables(toolbox: &Toolbox) -> Vec<(String, String)> {
    toolbox
        .variables
        .iter()
        .map(|v| {
            let mut facts: Vec<String> = v.source.iter().map(|s| visible(s)).collect();
            if v.only_agent {
                facts.push("only the agent has it".into());
            } else if v.differs {
                facts.push("differs from your terminal".into());
            }
            (visible(&v.name), facts.join(" \u{b7} "))
        })
        .collect()
}

/// What is said instead of the lists, or above them.
pub fn status(toolbox: &Toolbox) -> Option<&'static str> {
    match toolbox.state {
        ToolboxState::Reading => Some("Asking the programs for their versions\u{2026}"),
        ToolboxState::NotKnown => Some("Not known: that computer cannot be asked now."),
        ToolboxState::Ready => None,
    }
}
