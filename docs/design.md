---
type: design
created: 2026-12-21
status: draft
tags: [switchyard, design, ai-agents]
---
# Switchyard - Design

Date: 2026-12-21
Status: draft, from the brainstorm on 2026-12-21; updated the same day after the first mockup review (blank and scratch agents, "AI agents" naming, terminal-first layout, real CLI in the terminal)
Mockups: https://claude.ai/artifact/3YahgtRcjC6wYnHJDfFDSQ (private)
Name: **Switchyard** — like a railway switchyard, where many trains are coordinated, routed, separated and dispatched safely.

Items marked **(call)** were decided by the designer, not by the owner, and are open to correction. Everything else was decided by the owner during the brainstorm.

## 0. Terminology

- In the app, each unit of work is an **AI agent**: one Claude Code, Codex or OpenCode instance running in its own workspace. The UI never says "session".
- Internally (daemon, API, data model) the same thing is a **Session** record. Wherever this doc says "session", the UI says "agent".
- An agent is either **sourced** (started from a Jira, GitHub or Slack inbox item) or **blank** (started with "New agent", no source).

## 1. Intent

A native desktop "operating system" for working with AI coding agents (Claude Code, Codex and OpenCode). It takes work from Jira, GitHub and Slack, turns it into tasks, gives each task its own workspace and agent session, gives agents the stored credentials, and shows in one place what every agent is doing and which ones are waiting on me.

Agents already write the code well. What is missing is the layer around them: intake, setup, credentials, and keeping track of many agents at once.

## 2. Goals, non-goals, anti-goals

### Goals

- Run several Claude Code, Codex and OpenCode agents in parallel and always know which one needs me.
- Starting a task from a ticket, PR or Slack message takes one click: worktree, branch, brief, agent.
- Starting a blank agent with no ticket behind it is just as easy, including throwaway scratch work.
- The live terminal is the center of the app and takes most of the window.
- Every agent runs as if I had started it in my own terminal: my configuration, logins and environment. Switchyard only manages the sessions.
- Credentials stored in Switchyard reach every agent, in addition to what my terminal has.
- Every agent follows the global and per-repo/folder `CLAUDE.md` and `AGENTS.md` files.
- Native app on macOS (Mac look and feel), on Kubuntu (KDE look and feel) and on standard Ubuntu and Debian (GNOME look and feel), with embedded interactive terminals.
- Agents can run locally and on remote hosts.
- Built for me first, designed so the DevOps team can use it later.

### Non-goals (v1)

- A web UI or webview-based GUI.
- Running agents on EKS / cloud pods.
- Cost caps or budgets (visibility only).
- Gmail intake.
- An audit log of agent commands.
- Checking, limiting or approving what an agent does. That belongs in the Claude Code and Codex configuration, mine and the repository's. The two exceptions are in section 8.
- Replacing Claude Code or Codex. Switchyard drives them, it does not reimplement them.

### Anti-goals

- An agent that silently fails when credentials expire.

## 3. Decision log

| Area | Decision | By |
|---|---|---|
| GUI | Native look per platform: SwiftUI on macOS, Qt 6 / QML + Kirigami on Kubuntu (KDE) | owner |
| GNOME app | Standard Ubuntu and Debian get their own native app, next to the KDE one | owner |
| GNOME toolkit | GTK 4 + libadwaita + VTE in Rust, sharing the daemon's API types | **(call)** |
| Installers | macOS `.pkg`, Linux `.deb` | owner |
| Linux packages | Two self-contained packages, `switchyard-gnome` and `switchyard-kde`; one is installed at a time | **(call)** |
| Skills and plugins | View and manage them from Switchyard | owner |
| Agents keep state | Closing and reopening the app, or rebooting, restores every open agent | owner |
| Resume behaviour | A resumed agent keeps its conversation and waits for input | **(call)** |
| Core | Shared Rust daemon; all GUIs are clients | owner |
| Terminals | Embedded and interactive inside the app | owner |
| Pains to solve | Parallel agents, task setup, credentials, intake | owner |
| Audience | Me first, then the DevOps team | owner |
| Runtime | Local + remote hosts | owner |
| Autonomy | As in my own terminal. Switchyard has no checks or limits of its own, except the two of section 8 (2026-12-23; replaces the policies, approvals, plan review and sandbox of the first design) | owner |
| Rules | Every agent follows global + repo/folder `AGENTS.md` / `CLAUDE.md` | owner |
| Rule files | `CLAUDE.md` and `AGENTS.md` kept separate; global layer in the tools' native homes; app shows effective rules, does not enforce | owner |
| Task start | Worktree + branch, brief, suggested agent | owner |
| Layout | Sidebar + focus pane | owner |
| When an agent finishes | Draft PR, update ticket/thread, clean worktree, export to Obsidian — all optional, defaults in settings | owner |
| Intake | Auto inbox, I pick what goes to an agent | owner |
| Intake scope | Jira assigned to me; GitHub review requests + my PRs; Slack messages with the trigger emoji only (mentions and saved items are not fetched, `docs/slack.md`) | owner |
| Connectors | Direct APIs for intake; MCP servers for agents | owner |
| Write-back | As me, clearly tagged | owner |
| Secrets delivery | Credential helpers (AWS, git) + env vars (simple keys) | owner |
| AWS | An SSO session assumes a role for agents; 15-min creds, auto-refresh | owner |
| AWS in the Inbox | Tagged CloudWatch alarms and cost anomalies, read with the owner's SSO profiles, never with a role that Switchyard assumes (2026-12-25) | owner |
| AWS alarms | Only those with the tag set in Settings | owner |
| AWS costs | Checked once a day, listed from an amount set in Settings | owner |
| 1Password | A service account | owner |
| Other stores | macOS Keychain, KWallet | owner |
| Remote secrets | Local daemon brokers everything; nothing stored on remote hosts | owner |
| Knowledge | Own store, export to Obsidian | owner |
| Cost | Visibility only | owner |
| Notifications | Native OS notifications + menu bar / tray | owner |
| UI naming | Sessions are shown as "AI agents" everywhere in the UI | owner |
| Blank agents | An agent can be started with no intake ("New agent") | owner |
| Name | Switchyard: app Switchyard, daemon Switchyard Core, remote component Switchyard Runner, CLI `yard` | owner |
| Terminal first | The embedded terminal takes most of the window; everything else is compressed into a few rows above it | owner |
| Real CLI in the terminal | The terminal shows Claude Code's / Codex's own interface; the app adds no input field of its own | owner |
| OpenCode agents | OpenCode 2 is a third agent kind. `yard run` starts a private server on loopback with a new password for each run, and the terminal shows OpenCode's own screen (`docs/opencode.md`). OpenCode 1 is refused | owner |
| Scratch agents | A blank agent can run in an empty scratch folder; it either graduates into a repo on the local machine (done by the agent) or is finished and discarded | owner |
| Terminal substrate | none: the CLI runs directly in the terminal that shows it (`docs/direct-terminal.md`) | owner |
| IPC | JSON-RPC 2.0 over a Unix socket + event stream | **(call)** |
| Remote model | Same daemon runs on the remote host, local app connects over SSH | **(call)** |
| AWS attribution | `SourceIdentity` / session tags per agent | **(call)** |
| Desktop search | Agents found from the desktop's own search (KRunner, GNOME, Spotlight); it only opens the app, never answers or starts; names on by default, Inbox titles off (`docs/launcher.md`) | owner |

## 4. Architecture

```mermaid
flowchart LR
  subgraph Laptop["Mac or Kubuntu laptop"]
    GUI["Switchyard app<br/>SwiftUI / Qt+Kirigami"]
    CLI["yard CLI"]
    D["Switchyard Core (Rust)"]
    DB[(SQLite)]
    TM["Terminals in the app<br/>yard run"]
    SB["Secrets broker"]
    GUI <-- "JSON-RPC / UDS" --> D
    CLI <-- "JSON-RPC / UDS" --> D
    D --- DB
    GUI --> TM
    TM <-- "launch, exit" --> D
    D --- SB
  end
  subgraph Sources
    J[Jira]; G[GitHub]; S[Slack]
  end
  subgraph Stores
    OP[1Password]; KC[Keychain / KWallet]; SSO[AWS SSO]
  end
  subgraph Remote["Remote Debian host"]
    RD["Switchyard Runner"]; RT["yard run --host"]
  end
  D -- poll --> Sources
  SB --> Stores
  D <-- "SSH tunnel" --> RD
  TM -- "ssh -t" --> RT
  RD <-- "launch, exit" --> RT
  RT --> RC["claude / codex"]
  TM --> CC["claude"] & CX["codex"]
```

### 4.1 Components

| Name | What it is |
|---|---|
| **Switchyard** | The desktop app. macOS: SwiftUI + AppKit where needed, menu bar extra, terminals via Ghostty's terminal library, looking like Terminal.app. Kubuntu: Qt 6, QML + Kirigami, tray via KStatusNotifierItem, terminals via the Konsole KPart (fallback: QTermWidget). A client of Switchyard Core; holds no state of its own. |
| **Switchyard Core** (`switchyard-core`) | The Rust daemon on my machine. Runs as a launchd agent on macOS and a systemd user unit on Linux. Owns agents, worktrees and scratch folders, the secrets broker, intake pollers, notifications and the SQLite store. |
| **Switchyard Runner** (`switchyard-runner`) | The remote execution component on a remote Debian/Ubuntu host. Makes worktrees and scratch folders there, hands launches to the terminals that ssh opens, and forwards credential-helper and hook calls back to Core over the SSH tunnel. Holds no secrets and no intake **(call)**. |
| **`yard`** | The CLI over Core's API: `yard attach <agent>`, `yard new`, `yard host add`, `yard connect` and `yard query` for servers and databases, `yard plan`, `yard telemetry`, and the hook / credential-helper entry points that agents call. |

The Rust crates in `crates/`: `proto` (wire types of the API), `store` (SQLite), `workspace` (worktrees, scratch folders, launch commands, rule files), `secrets` (broker and key stores), `intake` (Jira, GitHub, Slack, Yumdrake and AWS sources, briefs, finish steps, Obsidian export), `usage` (token counts from the agents' logs), `extensions` (skills and plugins), `core` (the daemon), `yard` (the CLI), `runner` (transport to a remote host), `update` (signed releases and the helper that installs them), `search` (index of the conversations) and `launcher` (answers the desktop search).

### 4.2 Terminal model

An agent is the CLI itself, running directly in the terminal that shows it, with nothing in between. The app opens a terminal on `yard run <session-id>`; that process asks Core for the launch (arguments, environment, folder), starts Claude Code or Codex on its own pty and reports how it ends. For a remote host the terminal runs `ssh -t`, and `yard run --host` does the same there with the Runner. The full design is in `docs/direct-terminal.md`; the methods are in `docs/api.md`, "Direct terminal". This gives:

- the same mechanism on Mac, KDE, GNOME and remote hosts;
- exactly the interface of the CLI, drawn by the CLI;
- agents that survive a restart of Core, but not of the app: quitting stops them, and they come back with their conversation when the app opens again;
- one place per agent: `yard attach` moves it to any plain terminal, stopping it where it was.

Switchyard draws nothing inside the terminal, types nothing into it and adds no input field of its own. What the CLI asks is answered in its terminal.

Core knows whether an agent is running, idle or waiting for input from the agent's own hook events, never from what is on the screen.

**Reopening.** After a quit, a reboot or a crash, Core offers unfinished agents again with the CLI's own resume feature (`claude --resume`, `codex resume`) in the same workspace. The app reopens on the agent that was last open.

### 4.3 IPC (call)

JSON-RPC 2.0 over a Unix domain socket (`$XDG_RUNTIME_DIR/switchyard.sock` / `~/Library/Application Support/Switchyard/core.sock`), with a subscription stream for events (session state changes, notices, inbox updates). Simple to implement from Swift and Qt without pulling gRPC into either client. Socket permissions 0600; the daemon checks the peer UID.

## 5. Data model

| Entity | Key fields |
|---|---|
| SourceItem | source (jira, github, slack, yumdrake, aws), external id, URL, title, body snapshot, status, seen/dismissed |
| Session (shown as "agent") | id, name, source item (optional; none = manual), agent (claude, codex, opencode), host, workspace kind (worktree / folder / scratch), path, branch, graduated-to path, state (preparing, waiting on me, running, review, done, failed), started/ended, token usage. There is no separate task record: a task is a session with its source item |
| CredentialBinding | name, kind (aws-role, 1password, keychain, kwallet, secret service, env, AWS Secrets Manager), reference (role ARN, `op://` reference or item name; never a value), TTL, environment variable |
| Server (per agent) | session, id, protocol (SSH, RDP, Postgres, MongoDB), host, login, key or certificate facts. The password is in the key store and is deleted when the agent is finished, discarded or removed |
| Host | name, SSH target, daemon version, status |
| RepoConfig | path, default base branch, default agent, worktree root |
| Note | session, kind (plan / decision / summary), body, exported-to-Obsidian flag |

Core keeps its data in the data folder (`SWITCHYARD_DATA_DIR` names another one). `switchyard.db` is one SQLite file: settings, source items, sessions with their states and history, notes, usage by day and by model, hosts, repos, credential bindings, the servers of each agent, the Inbox's job and cost-check records, and a heartbeat. The search index is `search.db`. JSON files hold the rest, among them `calendar.json` (accounts and calendars), `telemetry.json` (the installation's id and what was counted), `aws.json` (whether AWS is connected and which logins expired; no token), `plan.json`, `progress.json`, `templates.json`, `teach.json`, `tunnels.json` and `slack-marks.json`. No secret value is in any of them: values are in the key store (Keychain on macOS; Secret Service or KWallet on Linux). Two tables of version 1, `approvals` and `policy_profiles`, are still created but nothing reads or writes them.

## 6. Agent lifecycle

```mermaid
stateDiagram-v2
  [*] --> Inbox
  [*] --> Preparing: New agent (blank)
  Inbox --> Preparing: Send to agent
  Preparing --> Running: worktree + branch + brief ready
  Running --> WaitingOnMe: question / turn over / interrupted
  WaitingOnMe --> Running: answered in the terminal
  Running --> Review: draft PR opened
  Review --> Done: merged or closed
  Running --> Failed
  Failed --> Running: retry
  Running --> Done: Finish & discard (scratch)
  Done --> [*]
```

### 6.1 Start a task

From an inbox item (or a pasted URL):

1. Create a git worktree under the repo's worktree root, on a branch named from the source, e.g. `DO-4631-dev-mongo-to-docdb`.
2. Write a task brief (`.switchyard/brief.md` in the worktree, git-ignored): ticket/PR/thread content, links, acceptance criteria, related tickets.
3. Suggest an agent (Claude Code or Codex) from the repo config; I confirm or change.
4. Start the agent with the brief.

### 6.2 Start a blank agent

"New agent" in the toolbar (⌘N / Ctrl+N) starts an agent with no ticket, PR or thread behind it. The sheet asks for:

- **Name** — free text; defaults to "Untitled agent".
- **Workspace**, one of:
  - **Repo + worktree** — a new worktree of a chosen repo on its own branch (default `scratch/<date>-<n>`).
  - **Existing folder** — runs in a chosen folder as-is, with no worktree; the sheet warns that edits land directly in that folder.
  - **Empty scratch folder** — `~/switchyard/scratch/<id>` with `git init`, so the Diff tab works.
- **Agent, host** — as for sourced agents.
- **First prompt** — optional; empty means the agent starts at a blank terminal.
- **Remote control** (Claude only) — on by default (Settings); starts Claude Code with `--remote-control`, so the owner can follow and steer the agent from claude.ai or the Claude app. It needs a claude.ai login on the computer the agent runs on, and while it is on Anthropic stores the conversation. A Claude Code that does not know the flag is started without it and a notice says so. `yard new --remote-control` / `--no-remote-control` set it for one agent.

Blank agents get the same credentials and CLAUDE.md / AGENTS.md rules as any other. Their source shows as "Manual". "Link to ticket…" attaches a source later, which enables the comment-back finish step.

### 6.3 Scratch agents: graduate or discard

A scratch agent ends one of two ways:

- **Graduate to repo** — the agent moves the scratch folder to a new local repo (default `~/IdeaProjects/<name-slug>`, location editable), keeps the git history and makes an import commit. It becomes an ordinary repo-backed agent. Adding a remote, creating a GitHub repo or pushing are separate steps **(call)**.
- **Finish & discard** — the agent ends and the scratch folder is deleted. Many scratch agents end this way: temporary work that never needs a repo.

The draft-PR and comment-back finish steps don't apply to a scratch agent unless it graduates and/or gets a source linked.

### 6.4 Finish a task

Each step is optional, with defaults in settings:

- open a draft PR linked to the source;
- comment on the Jira ticket / GitHub issue / Slack thread with a summary and PR link (as me, tagged "🤖 via Switchyard");
- remove the worktree once the PR is merged or the ticket is closed;
- export the agent's plan, decisions and summary to Obsidian.

**OpenCode agents** (`docs/opencode.md`, and OpenCode in `docs/api.md`) start the same way as the others. Their questions go to Core, and the answer goes back to OpenCode through its API, never typed into the terminal. Forms are answered in the terminal. Where Switchyard cannot see what an agent does, it says so and the agent goes on.

## 7. Intake

- The daemon polls each source on an interval (default 2 min **(call)**) into the **Inbox**. Nothing starts automatically; I pick what goes to an agent.
- **Jira:** open issues assigned to me (JQL editable in settings, default `assignee = currentUser() AND statusCategory != Done`).
- **GitHub:** PRs requesting my review; my PRs with failing checks or new review comments; issues assigned to me.
- **Slack:** any message I react to with a trigger emoji (default `:robot_face:`) from the first poll on.
- **Yumdrake:** my own failed deploy runs, never another person's. A run leaves the Inbox when a later deploy of the same job and environment leaves nothing to do about it, or when it was deleted in Yumdrake, or after 7 days; one an agent is on stays. The brief of an agent on a run is what Yumdrake hands to an AI, or without that only names, versions and states. Core posts nothing to Yumdrake.
- **AWS:** CloudWatch alarms that have my tag, while they fire, and cost anomalies from an amount I set. Cost Anomaly Detection is asked at most once a day for each chosen account, as AWS charges for it. There is no token: Core runs `aws` with my SSO profiles (9.5) and changes nothing in AWS ([aws.md](aws.md)).
- **Jira boards:** beside the Inbox, chosen boards have a page of their own, and a ticket dropped there is moved to In Progress and given an agent ([jira-boards.md](jira-boards.md)).
- Intake uses direct APIs with my tokens (Jira API token, GitHub token, Slack user token, a read-only Yumdrake token) stored in Keychain / KWallet.
- Agents use MCP servers (Atlassian, GitHub, Slack) for lookups while they work, and for Yumdrake its CLI, `yumdrake` ([yumdrake.md](yumdrake.md)).
- Inbox items show what changed since I last saw them and whether an agent is already working on them.
- **Connecting a source** (the contract is in [api.md](api.md), "Connectors"): Settings has one card per service (Jira, GitHub, Slack, Yumdrake and AWS under Sources, 1Password under Credentials) that says whether the login really works, as words and a shape, not by colour alone. One form asks for what the service needs (the AWS card takes no token: it shows the SSO profiles) and has Core check it before anything is stored; a refusal stays in the form beside its field. The token is never shown again. In the Mac and GNOME apps:
  - Every field is a bordered box with its label above; a refusal puts the keyboard on the refused field with its text selected. The value editor under Credentials looks the same, and its Show keeps the lines of a key.
  - Disconnect is offered in every state but "not connected".
  - The form cleans a pasted token, takes the site out of a pasted address, and sends the check on a connection of its own, so Cancel closes it and nothing is saved.
  - A source that is on and has a problem gets a row above the Inbox with a button that opens its card; the notification about a refused login does the same.
  - With a Core that cannot check, the form saves as before and the card says "Saved, not checked".
  - Core cannot tell an old site or email from a changed one, so the app reads the stored settings again before it saves and sends only what the owner changed.
  - The words, buttons and input rules are in `SwitchyardKit/Connectors.swift` with their tests; the GNOME and KDE apps take over the same cases.
- **Held notifications and the calendar** (the contract is in [api.md](api.md), "Calendar and held notifications"; design and reasons in [calendar.md](calendar.md) and the spec): while a meeting of my Google calendars runs, Core holds every notification and sends one summary when it ends, with the counts in the tray and on the icon still going. The calendar is read only, with my own Google client, and is not a connector: a meeting is no Inbox item and nothing of an event goes to an agent. The same hold can be started by hand for an hour from the tray, with no calendar. A hold always ends: by its time, by the click, or after 4 hours at most. Events are kept in memory only; a calendar that cannot be read holds nothing.
- **To verify early:** Slack's current API for saved items and the user-token scopes needed to read reactions.

## 8. What an agent may do

Whatever it may do in my own terminal. Switchyard starts the owner's `claude`, `codex` or `opencode` in the session's folder and adds only hooks that report what the agent is doing (docs/api.md, "What an agent reports"). They never decide, hold back or fail a call; the one answer a hook gives is the one the owner clicked in the app (docs/api.md, "Questions"). For OpenCode, `yard run` reads the agent's private server in place of hooks, and a repository's own OpenCode settings do not load ([opencode.md](opencode.md)). There are no policies, approvals, plan review or sandbox in Switchyard, and no admin lock on its settings. Two limits do apply:

- **Answers.** Core refuses an answer to a question when it comes from a process of an agent, and gives the owner's answer only to the agent that asked. See docs/api.md, "Who may answer".
- **Agents that open agents.** On this computer all agents together may open 10 agents in 10 minutes and have 20 open at once; the next open is refused. The owner's own opens are not counted. A host has limits of its own (docs/remote.md). See docs/api.md, "Agents that open agents".

Limits for the AI belong in the global configuration of Claude Code and Codex and in the configuration in each repository. Both load as they do in a terminal.

## 9. Secrets broker

### 9.1 Delivery

- **Every session gets every stored credential**, on this computer and on hosts. They add to what the owner's terminal already has and replace none of it. One that cannot be read does not stop a session: a notice names it.
- **Credential helpers (preferred).** AWS: a profile with `credential_process = yard creds aws` in an `AWS_CONFIG_FILE` that also holds the owner's own configuration. Git: `yard creds git` as an additional credential helper. Each call goes to the daemon, so the value is always fresh.
- **Environment variables.** For simple API keys: the variable named in the binding.
- **Yumdrake.** `YUMDRAKE_SERVER` and `YUMDRAKE_TOKEN`, from the agents' token only, never the one the Inbox uses. Both or neither: neither when a credential or my own shell sets one of them, when Yumdrake has refused the token, when a remote host would get an address of this computer, or when its Runner is too old.

### 9.2 AWS

- The daemon uses my AWS SSO session to assume the role named in the binding.
- Credentials last **15 minutes** and refresh automatically while the agent is active.
- Each AssumeRole sets `SourceIdentity` and session tags (`switchyard-agent=<id>`, `switchyard-user=<user>`) **(call)**. CloudTrail then shows which agent made each call.
- When my SSO session has expired, the daemon sends a notice asking me to log in again.

### 9.3 Other stores

- **1Password** — a service account.
- **macOS Keychain, KWallet or Secret Service (GNOME Keyring)** — for my own connector tokens (Jira, GitHub, Slack, Yumdrake) and for bindings I add by hand. Accessed by the daemon; agents get those that have a binding, and the Yumdrake agents' token. On macOS any program of the owner can read them.
- **AWS Secrets Manager** — a secret of the owner's AWS account, read and written with the `aws` CLI for a binding; the value goes only through the CLI's stdin and stdout.

### 9.4 Remote hosts

The local daemon is the only secrets broker. A remote agent's credential helpers call Switchyard Runner, which forwards the request over the SSH tunnel to the local daemon. Nothing is stored on the remote host. If my laptop is asleep, remote AWS credentials expire within 15 minutes.

### 9.5 AWS in the Inbox

- The Inbox does not use 9.2: it reads AWS with the SSO profiles of `~/.aws/config`, and the `aws` command finds and renews the login. Core reads the file, never writes it, and stores no key or token.
- The only questions: `sts get-caller-identity`, `cloudwatch describe-alarms`, `cloudwatch list-tags-for-resource`, `ce get-anomalies`. No role is assumed and `aws sso login` is never run.
- An agent on an alarm or a cost is told the name of the profile and nothing is added to its environment. It may do whatever that profile may do, and can use every other profile with a live login (8). The guide is [aws.md](aws.md).

### 9.6 Servers and databases

- The owner adds a server (SSH or RDP) or a database (Postgres or MongoDB) for one agent, by name. The agent runs commands there with `yard connect NAME -- COMMAND` and reads a database with `yard query NAME`. It is not shown the password, which is no lock: the agent runs as the owner. The passwords of an agent's servers are deleted when the agent is finished, discarded or removed; one in review keeps them.
- A database login is checked, and a query is refused when the login can write. The owner accepts each server's key before anything is sent. The guide is [servers.md](servers.md); it says what this does not protect.

## 10. Rules: CLAUDE.md and AGENTS.md

- Claude Code reads `CLAUDE.md`; Codex reads `AGENTS.md`. Both are kept separately, as they are today.
- **Global layer** — in the tools' native homes: `~/.claude/CLAUDE.md` and `~/.codex/AGENTS.md`. The app can open and edit them.
- **Repo and folder layers** — in each repo, at the root and in subfolders.
- Each agent has a **Rules** tab showing global → repo → folder for that agent's CLI, with the other tool's file alongside, so drift between the two is easy to see. The app shows; it does not enforce or block.
- The worktree inherits the repo's rule files automatically, since it is a checkout of the same repo.

## 11. Remote hosts (call)

- A remote host runs **Switchyard Runner**, installed with `yard host add <ssh-target>` (copies the binary, installs a systemd user unit).
- Switchyard Core keeps an SSH connection to each host and forwards the Runner's socket over it.
- Remote agents appear in the same sidebar, tagged with the host name. Attaching runs `yard attach` through the tunnel.
- Worktrees on a remote host live under its own worktree root; the repo must be cloned there.
- Still open: whether the laptop should be able to hand a running local agent to a remote host.

## 12. User interface

Both apps have the same structure and differ only in platform conventions.

### 12.1 Main window: sidebar + focus pane

- **Sidebar**
  - Inbox (count)
  - AI Agents, grouped as:
    - Waiting on me (count, highlighted)
    - Running
    - Review
    - Done
  - Terminals: plain shells with your login shell, below the agents; not agents (`docs/superpowers/specs/2026-12-28-terminals-and-places-design.md`)
  - Plan and Timeline
  - Skills & Plugins
  - Hosts
  - Settings
  - Also Questions, Branches, Limits, Logs, Machine, Usage and Search old work. On KDE, Timeline, Branches, Search old work, Logs, Usage, Machine and Skills & Plugins are under Tools, and Hosts is in Settings
- **Toolbar**: search, **New agent**.
- **Focus pane** for the selected agent: its terminal, and panels about it. The terminal is always there at its full size, and a thin strip of icons on its right opens a panel laid over it: Files, Environment, Servers, Log bundles, Pull request, Brief, Diff, Rules, Info or Workers (the names of the KDE app; GNOME and macOS say Bundles) (`docs/superpowers/specs/2026-12-23-agent-side-panel-design.md`, `docs/superpowers/specs/2026-12-23-workers-diagram-design.md`).
  - **Terminal** — the agent's own CLI (Claude Code or Codex), live and interactive
  - **Brief** — the task brief and source link
  - **Diff** — changes in the worktree vs base branch
  - **Rules** — effective CLAUDE.md / AGENTS.md
  - **Info** — agent, host, branch, tokens and cost
  - **Workers** — the agent, its subagents, theirs and its background commands as boxes joined by lines, live (`docs/superpowers/specs/2026-12-23-workers-diagram-design.md`)
- **Header** of the focus pane: task title, source link (or "Manual" + Link to ticket…), agent badge, host, state. Scratch agents also show **Graduate to repo…** and **Finish & discard**.

**Terminal first.** The live terminal takes most of the window. Everything else is compressed above it: one header row (key, title, agent, host, state) and a banner of one row only when needed. The branch (or folder) and the source are at the top of Info.

**The orange bar.** A waiting agent's banner says what it asks: the question itself, "Wants to run a command", "Has a plan for you", or "Finished, your turn". All of it is a button that opens a dropdown over the terminal (which keeps its size) with the question, the answers, a text field and **Show in terminal**, which scrolls to where the agent printed it. It never opens by itself, and it and a side panel are never open together. An answer goes through the CLI's own hook, or is typed into the agent's terminal; with the terminal elsewhere nothing is typed (`docs/superpowers/specs/2026-12-23-answer-questions-design.md`).

Notifications auto-dismiss after a few seconds so they never sit on top of the controls.

### 12.2 macOS specifics

- SwiftUI `NavigationSplitView` with source-list sidebar, toolbar, and unified title bar.
- Menu bar extra with "Waiting on me" count; clicking shows the agents that wait.
- Ghostty's terminal library (drawn by the GPU) running `yard attach`. It takes font, size, colours and cursor from the default profile of Terminal.app, light or dark, and never reads a Ghostty configuration. It runs any program given as arguments, environment and folder, keeps reading while it is hidden, and ends the program with everything it started when it is closed. The library is built from a pinned Ghostty release by `apps/macos/scripts/build-ghostty.sh`.

### 12.3 KDE specifics

- Kirigami `ApplicationWindow` with a global drawer / sidebar and page rows, Breeze styling.
- Tray icon (KStatusNotifierItem) with "Waiting on me" count.
- KNotification.
- Konsole KPart running `yard attach`.

### 12.4 GNOME specifics (call)

- libadwaita `AdwNavigationSplitView` with sidebar and header bar, following the GNOME HIG and the system light / dark setting.
- The panel over the terminal is a `GtkOverlay` child, so it takes no space from the terminal. It slides with an `AdwTimedAnimation`, which libadwaita skips when the desktop turns animations off.
- VTE terminal running `yard attach`.
- `GNotification`.
- Tray icon through StatusNotifierItem where the desktop shows one (Ubuntu does by default; Debian's GNOME needs an extension). Without a tray, the sidebar count and notifications carry the waiting count.
- Secret Service (GNOME Keyring) for tokens.
- Supports Ubuntu 24.04+ and Debian 13+.

### 12.5 Screens

1. Inbox — sources, filters, items, "Send to agent".
2. Send-to-agent sheet (from the inbox) — place under "Work in" (repo + worktree, existing folder or empty scratch folder), then only the fields of that place (repo and branch for a worktree), agent, host, brief preview.
2a. New agent sheet (blank) — name, workspace (repo / folder / scratch), branch, agent, host, first prompt, remote control.
3. Agent — header row, banner when needed; terminal fills the rest, with the views of 12.1 over it.
4. Settings — a side menu with General, Sources, Agents, Repositories, Credentials, Hosts, Finishing work, Templates, Obsidian export, Telemetry, Disk.

### 12.6 Skills & Plugins

- One list of skills and plugins for Claude Code and Codex, filtered by CLI, kind, scope and text.
- Detail: description, version, source, path, files, rendered SKILL.md or README, and which plugin a skill belongs to.
- Turn on or off, install from a marketplace, update, remove; add and remove marketplaces.
- The parts of a plugin that are programs (hooks, MCP servers) are named.
- Each agent's Info tab lists the skills and plugins it sees.

### 12.7 Desktop search

- Agents are found from KRunner (KDE), GNOME's overview and Spotlight (Mac), by name, ticket key, project and branch. The search only opens the app; it never answers, starts or sends.
- A small helper program on Linux speaks both desktops' search protocols and asks Core; the Mac app writes its own index and has an address scheme (`switchyard://`). No App Intents: their metadata needs Xcode, which the release machine does not have. Whether Spotlight shows the index is not yet seen ("Trial result" in `docs/superpowers/specs/2026-12-26-launcher-design.md`).
- Settings, General, "Desktop search": names of agents on by default; Inbox titles off by default. Off removes the names from the Mac's index.
- The owner's guide, with what works while the app is closed: [launcher.md](launcher.md).

## 13. Notifications

- Native notifications, among them for: an agent starts to wait for me, agent finished, agent failed, a credential is not available, a new version, a source's login that is refused, pull request checks that failed or a review that came, a meeting that soon begins while agents wait, the one summary after a calendar hold, a server that needs me, and an agent's limit. The kinds are listed in docs/api.md, "Events".
- Menu bar / tray badge with the "Waiting on me" count, and the same number on the app's icon in the Dock (macOS), Ubuntu's dock and Plasma's task manager.
- Clicking a notification opens the agent; one that waits for an answer opens at its terminal.
- Notifications auto-dismiss after about 5 seconds, so they never cover controls for long; the menu bar / tray keeps the waiting count.

## 14. Knowledge and Obsidian export

- The app keeps its own store (SQLite): briefs, plans, decisions, summaries.
- Export writes Markdown notes into the vault, e.g. `Second Brain/Switchyard Logs/<YYYY-MM-DD> <agent name>.md`, with frontmatter (source, repo, branch, PR, agent) and links back. Path configurable.
- Export is manual or automatic when an agent finishes, per settings.

## 15. Cost visibility

- Per agent and per day: tokens and estimated cost for Claude Code and Codex.
- Source: the agents' own session logs and usage output (Claude Code transcripts under `~/.claude/projects`, Codex sessions under `~/.codex/sessions`). **To verify** which fields each currently exposes.
- Visibility only; no caps in v1.
- Telemetry is off until it is switched on in Settings, Telemetry. Then the figures go to a collector of the owner's own, with OpenTelemetry over HTTP. Prompts, answers, commands, file names and paths are never sent. The guide is [telemetry.md](telemetry.md).

## 16. Security model

Agents run with the owner's rights; Switchyard is no boundary against them. What it does protect:

| Threat | Mitigation |
|---|---|
| Another user of the computer talks to the daemon | UDS 0600, peer UID check |
| A remote host uses this computer | The link serves only the reports, credentials and runs of that host's own sessions (docs/remote.md) |
| Secrets leak through Switchyard | Values stay in their store; never in logs, notices, command lines or stored files |
| A forged update | Packages are signed with the release key |
| Work is lost when I clean up | Finish and discard refuse a worktree with uncommitted changes |
| An agent answers a question for me | Core refuses an answer that comes from a process of an agent; the owner's answer goes only to the agent that asked (docs/api.md, "Who may answer") |
| An agent opens agents in a loop | At most 10 opened in 10 minutes and 20 open at once on this computer (docs/api.md, "Agents that open agents") |
| An agent reads a server's or a database's password | Not prevented: it is not shown the password, but it runs as the owner and can get it. The password is deleted when the agent is finished. For a database, use a login that can only read; `yard query` refuses one that can write (docs/servers.md) |
| Telemetry sends my work | Off by default; no prompts, answers, commands, file names or paths; names need their own switch (docs/telemetry.md) |
| The calendar or AWS login is kept in a file | `calendar.json` and `aws.json` hold no secret; calendar access is read only and AWS has no token (docs/calendar.md, docs/aws.md) |

## 17. Tech stack

| Part | Choice |
|---|---|
| Daemon / CLI | Rust, tokio, rusqlite, serde, `git` CLI for worktrees **(call)** |
| AWS | The `aws` CLI, version 2, with the owner's SSO profiles; no AWS SDK |
| 1Password | `op` CLI with service account token, or 1Password SDK |
| Keychain / KWallet | The system's `security` tool on macOS, so "Always Allow" outlives an update; Secret Service / KWallet D-Bus on Linux |
| macOS app | Swift 6, SwiftUI, libghostty, UserNotifications, LocalAuthentication |
| KDE app | Qt 6, QML, Kirigami, KF6 (KNotifications, KStatusNotifierItem, KWallet, KParts/Konsole) |
| GNOME app | Rust, gtk4-rs, libadwaita, VTE |
| Packaging | macOS: signed + notarized .pkg (+ Homebrew cask); Ubuntu, Debian and Kubuntu: .deb (+ Flatpak later) |

## 18. v1 scope (proposal)

**M1 — Core**
- Switchyard Core + `yard`, SQLite, agents in terminals, worktrees and scratch folders, Claude Code + Codex launch.

**M2 — Mac app**
- Sidebar + focus pane, terminal-first layout with the embedded CLI, New agent (blank, incl. scratch graduate / discard), Waiting on me, menu bar, notifications.

**M4 — Secrets**
- AWS role + credential_process, git helper, 1Password, Keychain.

**M5 — Intake**
- Jira, GitHub, Slack and Yumdrake inbox; Send to agent; brief generation; finish actions.

**M6 — KDE app**
- Parity with Mac.

**M6b — GNOME app**
- Parity with Mac.

**M7 — Remote hosts**
- Switchyard Runner, SSH tunnel, brokered secrets.

**Later**
- Obsidian export polish, cost history.

## 19. Open questions

1. Can agents trigger a TerraDuckTel plan via its API and read the output?
2. Slack saved-items API and reaction scopes.
3. Should a running local agent be movable to a remote host?
4. Team rollout: does each engineer run their own daemon with their own SSO, or is there a shared host?
5. Graduation: default destination for graduated scratch agents (`~/IdeaProjects/<name>`?), and whether "Graduate" should also offer to create a GitHub repo in one step.

## 20. Risks

- "Existing folder" agents edit files in place with no worktree; easy to lose track of changes. Mitigated by the warning in the sheet and the Diff tab (when the folder is a git repo).

- Native UIs on three toolkits multiply the UI work; mitigated by keeping all logic in the daemon and having agents write the UI code.
- Claude Code and Codex change fast; hook and config formats may move. Keep the adapters thin.
- Konsole KPart embedding and terminal state detection need early spikes.
- Slack and Jira API limits for polling.

## 21. Brand

**Name.** A railway switchyard is where many trains are coordinated, routed, separated and dispatched safely — the same job Switchyard does for AI agents.

| Part | Name |
|---|---|
| Desktop app | Switchyard |
| Rust daemon | Switchyard Core |
| Remote execution component | Switchyard Runner |
| CLI | `yard` |

**Palette**

| Color | Hex | Use |
|---|---|---|
| Graphite | `#242424` | App icon background, terminal chrome, selected chips |
| Signal Orange | `#F57400` | The flag in the mark; primary buttons, badges, toggles, selection tint |
| Off-white | `#FAF9F6` | App backgrounds, mark on dark |
| Carbon Black | `#111111` | Wordmark, terminal background, text on Signal Orange |

Contrast rules: text on Signal Orange is Carbon Black, never white (white on `#F57400` is about 2.6:1). Orange *text* on light backgrounds uses a darker shade, `#A84F00`, for 4.5:1.

**Logo.** A Y-shaped switch — a straight track with a branch line leaving it — with a Signal Orange flag at the branch. The wordmark is "Switchyard" in a heavy geometric sans, black, or white on dark backgrounds. The app icon is the mark in Off-white on a Graphite rounded square with a thin rim; the favicon, for small sizes, has no rim and a larger mark.

![Switchyard logo](../branding/switchyard-logo.svg)

Files and which to use where: `branding/README.md`.

