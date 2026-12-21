<p align="center"><img src="branding/switchyard-icon.svg" width="96" alt="Switchyard"></p>

# Switchyard

A native desktop control room for AI coding agents (Claude Code and Codex) on macOS and Linux (KDE).

A railway switchyard is where many trains are coordinated, routed, separated and dispatched safely. Switchyard does that for agents: it takes work from Jira, GitHub and Slack (or starts a blank agent), gives each agent its own workspace and terminal, keeps it inside configurable guardrails with short-lived scoped credentials, and shows in one window which agents are running and which are waiting on you.

## Components

| Part | Name |
|---|---|
| Desktop app (SwiftUI on macOS, Qt 6 + Kirigami on KDE) | **Switchyard** |
| Rust daemon | **Switchyard Core** |
| Remote execution component | **Switchyard Runner** |
| Guardrails and permissions | **Switchyard Policies** |
| CLI | **`yard`** |

## Status

Design stage. Nothing is built yet.

- [Design document](docs/design.md)
- [Branding](branding/README.md)

## License

[MIT](LICENSE)
