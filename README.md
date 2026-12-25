<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="branding/switchyard-logo-dark.svg">
    <img src="branding/switchyard-logo.svg" width="360" alt="Switchyard">
  </picture>
</h1>

A native desktop control room for AI coding agents (Claude Code and Codex) on macOS and Linux (KDE and GNOME).

A railway switchyard is where many trains are coordinated, routed, separated and dispatched safely. Switchyard does that for agents: it takes work from Jira, GitHub, Slack and your failed Yumdrake deploys (or starts a blank agent), gives each agent its own workspace and terminal, hands it the credentials you stored, and shows in one window which agents are running and which are waiting on you.

## Components

| Part | Name |
|---|---|
| Desktop app (SwiftUI on macOS, Qt 6 + Kirigami on KDE, GTK 4 + libadwaita on GNOME) | **Switchyard** |
| Rust daemon | **Switchyard Core** |
| Remote execution component | **Switchyard Runner** |
| CLI | **`yard`** |

## What an agent may do

An agent runs as if you had started `claude` or `codex` yourself in a terminal: your configuration, your logins, your environment. Switchyard manages the sessions and does not check, limit or approve anything an agent does. Your limits belong in your own Claude Code and Codex configuration (`~/.claude`, `~/.codex`) and in the configuration in your repositories.

## Status

Early version, in testing: see the [releases](https://github.com/rcss-labs/switchyard/releases). Not yet recommended for important accounts or repositories.

Real Claude Code and Codex sessions have been run through Core on macOS (arm64): folder trust, and resuming the conversation after Core and the agent were killed. Not yet tested: the Jira, GitHub and Slack connectors with real accounts, AWS role credentials, 1Password and KWallet, a Runner on a real remote host, the packages on real desktops (the Linux ones were installed in clean containers, x86-64 under emulation; the macOS one was unpacked and its signature checked). The macOS package is not signed or notarized with an Apple Developer ID.

The Yumdrake connection is tested on Linux against a real Yumdrake running its demo on Floci, a local stand-in for AWS (`scripts/yumdrake-real.sh`), not against a real deployment.

## Packages

| System | Package | Built with |
|---|---|---|
| macOS 15 or later, Apple silicon | `Switchyard-<version>.pkg` | `packaging/macos/build-pkg.sh` |
| Kubuntu 26.04 | `switchyard-kde_<version>_<arch>.deb` | `packaging/linux/build-deb-container.sh` |
| Ubuntu 24.04 and 26.04, Debian 13 | `switchyard-gnome_<version>_<arch>.deb` | `packaging/linux/build-deb-container.sh` |

Claude Code or Codex must already be installed and signed in.

An installed copy tells you when a new version is released here, and **Update Now** installs it. Running agents stop for the update and come back with their conversation. Only packages signed with Switchyard's release key are accepted.

## Documentation

- [Core API](docs/api.md)
- [Remote hosts](docs/remote.md)
- [The suggested repository](docs/workspaces.md)
- [How agents run in the app's terminals](docs/direct-terminal.md)
- [Slack setup](docs/slack.md)
- [Yumdrake setup](docs/yumdrake.md)
- [Releasing](docs/releasing.md)
- [Design document](docs/design.md) and [build plan](docs/plan.md)
- [Branding](branding/README.md)

## License

[MIT](LICENSE)
