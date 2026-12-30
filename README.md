<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="branding/switchyard-logo-dark.svg">
    <img src="branding/switchyard-logo.svg" width="360" alt="Switchyard">
  </picture>
</h1>

<p align="center">
  <a href="https://github.com/rcss-labs/switchyard/releases"><img src="https://img.shields.io/github/v/release/rcss-labs/switchyard" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="License: MIT"></a>
  <a href="#installation-and-updates"><img src="https://img.shields.io/badge/platforms-macOS%20%7C%20Linux-lightgrey" alt="Platforms: macOS and Linux"></a>
  <a href="https://github.com/rcss-labs/switchyard/stargazers"><img src="https://img.shields.io/github/stars/rcss-labs/switchyard?style=flat" alt="GitHub stars"></a>
  <a href="https://github.com/rcss-labs/switchyard/issues"><img src="https://img.shields.io/github/issues/rcss-labs/switchyard" alt="Open GitHub issues"></a>
  <a href="https://github.com/rcss-labs/switchyard/releases"><img src="https://img.shields.io/github/downloads/rcss-labs/switchyard/total" alt="Total release asset downloads"></a>
</p>

A native desktop control room for Claude Code, Codex and OpenCode on macOS and Linux (KDE and GNOME).

Run several coding agents in one window, each with its own workspace and terminal. Start from a Jira ticket, GitHub issue, Slack message, failed Yumdrake run, AWS alarm or a blank agent, then see who is working, who needs your answer and what is ready to review.

Switchyard takes its name from a railway switchyard, where trains are coordinated, routed and dispatched.

## What you can do

- **Keep work separate.** Give an agent a Git worktree, an existing folder or a scratch workspace.
- **Follow the work.** Use live terminals, diffs, plans and pull requests to see what each agent is doing.
- **Go on with another engine.** When an agent reaches its limit, it can go on with Claude Code, Codex or OpenCode, in the same agent, and the new engine gets the conversation. Switchyard can do this by itself, if you turn it on.
- **Open plain terminals.** A section in the sidebar holds shells with your login shell on this computer, for work that needs no agent. They are not agents.
- **Find what needs you.** Answer the questions of all agents in one place, and use the timeline to understand when they worked or waited.
- **Let agents open agents.** An agent can hand a separate piece of work to a new agent, within limits, and you are told.
- **Work across machines.** Run agents on remote hosts over SSH and open tunnels to services on those hosts.
- **Give an agent a server or a database.** It runs commands over SSH or reads from Postgres and MongoDB by name, and is not shown the password. RDP desktops open for you.
- **See your failed deploys.** Your own failed Yumdrake runs come to the Inbox, and agents can look at deploys with a login of their own.
- **See what breaks or gets expensive.** Tagged CloudWatch alarms and unusual AWS costs come to the Inbox, read with your own SSO profiles.
- **Stay undisturbed in meetings.** With your Google Calendar, notifications wait until a meeting is over.
- **Find agents from the desktop.** Type an agent's name in KRunner or GNOME's overview, or open a `switchyard://` address on the Mac.
- **Inspect logs and usage.** Search large local or remote logs, track agent usage, and send figures to an OpenTelemetry collector of your own.

## Get started

1. Install Claude Code, Codex or OpenCode 2 and sign in. Switchyard uses your existing CLI configuration and login. For OpenCode, see the [OpenCode guide](docs/opencode.md).
2. Download the package for your system from the [releases page](https://github.com/rcss-labs/switchyard/releases) and install it. See the supported systems below.
3. Open **Switchyard** and choose **New agent**. Select Claude Code, Codex or OpenCode, choose a repository, existing folder or scratch workspace, and describe the task.
4. Work with the agent in its terminal. Switch between agents to answer questions and review their changes.

Jira, GitHub, Slack, Yumdrake, AWS and Google Calendar connections are optional. You can start with a blank agent and add sources in Settings later.

## Components

| Component | Purpose | Source |
|---|---|---|
| **Switchyard** | Native desktop app: SwiftUI on macOS, Qt 6 + Kirigami on KDE, GTK 4 + libadwaita on GNOME | [macOS](apps/macos), [KDE](apps/kde), [GNOME](apps/gnome) |
| **Switchyard Core** | Rust daemon that manages agents and application state | [crates/core](crates/core) |
| **Switchyard Runner** | Remote execution component reached over SSH | [crates/runner](crates/runner) |
| **`yard`** | CLI used by the app and agents to talk to Core | [crates/yard](crates/yard) |

## Agent permissions

An agent runs as if you had started `claude`, `codex` or `opencode` yourself in a terminal: your configuration, your logins, your environment. Switchyard shows you the questions an agent asks and passes on your answers. It does not decide what an agent may do. It refuses answers that come from an agent's own processes, and it limits how many agents other agents can open, but neither is a wall: an agent runs as you. OpenCode asks nothing unless you configure it to. Your limits belong in your own Claude Code, Codex and OpenCode configuration (`~/.claude`, `~/.codex`, and your OpenCode configuration). Claude Code and Codex also follow the configuration in your repositories. OpenCode does not under Switchyard: a repository's own OpenCode settings do not load.

## Status

Early version, in testing: see the [releases](https://github.com/rcss-labs/switchyard/releases). Not yet recommended for important accounts or repositories.

Real Claude Code and Codex sessions have been run through Core on macOS (arm64): folder trust, and resuming the conversation after Core and the agent were killed. Not yet tested: the Jira, GitHub and Slack connectors with real accounts, AWS role credentials, 1Password and KWallet, a Runner on a real remote host, the packages on real desktops (the Linux ones were installed in clean containers, x86-64 under emulation; the macOS one was unpacked and its signature checked). The macOS package is not signed or notarized with an Apple Developer ID.

These parts are tested on Linux with real programs, but not with real accounts. The scripts are in [scripts](scripts); the one for the desktop search is `apps/kde/scripts/e2e-launcher.sh`.

| Part | Tested with | Not tested |
|---|---|---|
| Yumdrake | a real Yumdrake with its demo on Floci, a local stand-in for AWS | a real deployment |
| AWS alarms and costs | alarms: the real AWS CLI on Floci | unusual costs, a real AWS account |
| Servers and databases | a real SSH server, PostgreSQL and MongoDB in containers | RDP desktops (no automatic test with a real one), RDS, Aurora, DocumentDB |
| Google Calendar | a stand-in of Google | a real Google account |
| OpenCode | OpenCode 2.6.7 with a stand-in of a model provider | a real provider |
| Telemetry | a real OpenTelemetry collector with Grafana | a service on the internet |
| Desktop search | KRunner's own library | KRunner's window, GNOME's overview and Spotlight on a real desktop |

## Installation and updates

| System | Package | Built with |
|---|---|---|
| macOS 15 or later, Apple silicon | `Switchyard-<version>.pkg` | `packaging/macos/build-pkg.sh` |
| Kubuntu 26.04 | `switchyard-kde_<version>_<arch>.deb` | `packaging/linux/build-deb-container.sh` |
| Ubuntu 24.04 and 26.04, Debian 13 | `switchyard-gnome_<version>_<arch>.deb` | `packaging/linux/build-deb-container.sh` |

On Linux, install the package for your desktop: KDE and GNOME packages both provide `/usr/bin/switchyard`, so install only one.

An installed copy tells you when a new version is released here, and **Update Now** installs it. Updating stops running agents. When you restart Switchyard, they return with their conversations; an agent interrupted during work waits for you to press **Continue**. Only packages signed with Switchyard's release key are accepted.

## Development

The shared Rust workspace contains Core, Runner, `yard` and their supporting crates. With a Rust toolchain and native build tools installed, run these commands from the repository root:

```sh
cargo build --workspace
cargo fmt --all -- --check
scripts/test-critical.sh
```

Desktop clients have separate build requirements and checks:

- **macOS:** [Makefile](apps/macos/Makefile) and [build scripts](apps/macos/scripts). Building the app requires Xcode and builds the Ghostty terminal library.
- **KDE:** [build and test instructions](apps/kde/README.md#build-and-test-container-only-the-mac-has-no-qt).
- **GNOME:** [container build instructions](apps/gnome/Dockerfile.build). The GNOME app is a separate Rust workspace under `apps/gnome`.
- **Packages:** [release process](docs/releasing.md) and [packaging scripts](packaging).

## Documentation

**Using Switchyard**

- [Working with agents](docs/agents.md): questions, plans, switching the engine, agents that open agents
- [OpenCode agents](docs/opencode.md)
- [Remote hosts](docs/remote.md)
- [Servers and databases for an agent](docs/servers.md)
- [Routines](docs/routines.md): agents that start by themselves at set times
- [How Switchyard suggests a repository](docs/workspaces.md)
- [Agents in the desktop's search](docs/launcher.md)

**Connections**

- [Slack](docs/slack.md)
- [Jira boards](docs/jira-boards.md)
- [Yumdrake](docs/yumdrake.md)
- [AWS alarms and unusual costs](docs/aws.md)
- [Google Calendar](docs/calendar.md)
- [Telemetry to a collector of your own](docs/telemetry.md)

**How it is built**

- [Core API](docs/api.md)
- [How agents run in the app's terminals](docs/direct-terminal.md)
- [Design document](docs/design.md) and [build plan](docs/plan.md)
- [Releasing](docs/releasing.md)
- [Branding](branding/README.md)

## License

[MIT](LICENSE)
