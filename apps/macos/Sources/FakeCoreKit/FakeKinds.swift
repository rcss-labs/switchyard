import Foundation
import SwitchyardKit

/// The kinds of agent a Core with `agent_opencode` reports: the same table as the protocol fixture
/// (crates/proto/tests/fixtures/agent_kinds.json), with invented names for the owner's own.
public enum FakeKinds {
    public static let json = #"""
    {"kinds": [
      {"wire": "claude", "name": "Claude Code", "program": "claude", "rules_file": "CLAUDE.md", "home": "~/.claude",
       "abilities": {"answers": "hook", "steps": true, "limits": true, "search": true, "reads_known": true,
                     "remote_control": true, "short_questions": true, "skills": true, "instructions": "system_prompt"}},
      {"wire": "codex", "name": "Codex", "program": "codex", "rules_file": "AGENTS.md", "home": "~/.codex",
       "abilities": {"answers": "keys", "steps": true, "limits": true, "search": true, "reads_known": false,
                     "remote_control": false, "short_questions": true, "skills": true, "instructions": "config"}},
      {"wire": "opencode", "name": "OpenCode", "program": "opencode", "rules_file": "AGENTS.md", "home": "~/.config/opencode",
       "abilities": {"answers": "api", "steps": false, "limits": false, "search": false, "reads_known": false,
                     "remote_control": false, "short_questions": false, "skills": false, "instructions": "first_message"},
       "asks_less": "OpenCode runs commands and edits files without asking, unless your OpenCode configuration says otherwise."}
    ]}
    """#

    /// What a Core with `agent_opencode` answers to `agents.kinds`.
    public static var threeKinds: AgentKinds {
        get throws { try CoreJSON.decoder.decode(AgentKinds.self, from: Data(json.utf8)) }
    }
}
