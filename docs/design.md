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

- In the app, each unit of work is an **AI agent**: one Claude Code or Codex instance running in its own workspace, under a policy. The UI never says "session".
- Internally (daemon, API, data model) the same thing is a **Session** record. Wherever this doc says "session", the UI says "agent".
- An agent is either **sourced** (started from a Jira, GitHub or Slack inbox item) or **blank** (started with "New agent", no source).

## 1. Intent

A native desktop "operating system" for working with AI coding agents (Claude Code and Codex). It takes work from Jira, GitHub and Slack, turns it into tasks, gives each task its own isolated workspace and agent session, keeps agents inside configurable guardrails and scoped credentials, and shows in one place what every agent is doing and which ones are waiting on me.

Agents already write the code well. What is missing is the layer around them: intake, setup, isolation, credentials, approvals, and keeping track of many agents at once.

## 2. Goals, non-goals, anti-goals

### Goals

- Run several Claude Code and Codex agents in parallel and always know which one needs me.
- Starting a task from a ticket, PR or Slack message takes one click: worktree, branch, brief, agent, policy.
- Starting a blank agent with no ticket behind it is just as easy, including throwaway scratch work.
- The live terminal is the center of the app and takes most of the window.
- Agents get only the credentials their policy allows, short-lived and scoped, never my personal admin creds.
- Guardrails are configurable in the app, with a balanced default and per-agent overrides. Nothing is hardcoded.
- Every agent follows the global and per-repo/folder `CLAUDE.md` and `AGENTS.md` files.
- Native app on macOS (Mac look and feel), on Kubuntu (KDE look and feel) and on standard Ubuntu and Debian (GNOME look and feel), with embedded interactive terminals.
- Agents can run locally and on remote hosts.
- Built for me first, designed so the DevOps team can use it later.

### Non-goals (v1)

- A web UI or webview-based GUI.
- Running agents on EKS / cloud pods.
- Cost caps or budgets (visibility only).
- Gmail intake.
- A full audit log of every agent command (approvals only; CloudTrail covers AWS actions).
- Replacing Claude Code or Codex. Switchyard drives them, it does not reimplement them.

### Anti-goals

- An agent that can write to prod, run `terraform apply`, merge PRs or read raw secret values under the default policy.
- My personal SSO admin credentials ending up in an agent's environment.
- Guardrails that live only in prompts or rule files, with nothing behind them.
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
| Pains to solve | Parallel agents, task setup, credentials & guardrails, intake | owner |
| Audience | Me first, then the DevOps team | owner |
| Runtime | Local + remote hosts | owner |
| Autonomy | Balanced default, adjustable per agent | owner |
| Rules | Every agent follows global + repo/folder `AGENTS.md` / `CLAUDE.md` | owner |
| Rule files | `CLAUDE.md` and `AGENTS.md` kept separate; global layer in the tools' native homes; app shows effective rules, does not enforce | owner |
| Policy storage | GUI-only settings, nothing hardcoded | owner |
| Approvals | Once / this agent / always | owner |
| Audit | Approvals only | owner |
| Task start | Worktree + branch, brief, suggested agent + policy, plan step first | owner |
| Layout | Sidebar + focus pane | owner |
| When an agent finishes | Draft PR, update ticket/thread, clean worktree, export to Obsidian — all optional, defaults in admin settings | owner |
| Intake | Auto inbox, I pick what goes to an agent | owner |
| Intake scope | Jira assigned to me; GitHub review requests + my PRs; Slack mentions, saved items, emoji trigger | owner |
| Connectors | Direct APIs for intake; MCP servers for agents | owner |
| Write-back | As me, clearly tagged | owner |
| Secrets delivery | Credential helpers (AWS, git) + env vars (simple keys) | owner |
| AWS | SSO session assumes a scoped agent role; 15-min creds, auto-refresh | owner |
| 1Password | Service account limited to a dedicated "Agents" vault | owner |
| Other stores | macOS Keychain, KWallet | owner |
| Remote secrets | Local daemon brokers everything; nothing stored on remote hosts | owner |
| Knowledge | Own store, export to Obsidian | owner |
| Cost | Visibility only | owner |
| Notifications | Native OS notifications + menu bar / tray | owner |
| UI naming | Sessions are shown as "AI agents" everywhere in the UI | owner |
| Blank agents | An agent can be started with no intake ("New agent") | owner |
| Name | Switchyard: app Switchyard, daemon Switchyard Core, remote component Switchyard Runner, guardrails Switchyard Policies, CLI `yard` | owner |
| Terminal first | The embedded terminal takes most of the window; everything else is compressed into a few rows above it | owner |
| Real CLI in the terminal | The terminal shows Claude Code's / Codex's own interface; the app adds no input field of its own | owner |
| Scratch agents | A blank agent can run in an empty scratch folder; it either graduates into a repo on the local machine (done by the agent) or is finished and discarded | owner |
| Terminal substrate | none: the CLI runs directly in the terminal that shows it (`docs/direct-terminal.md`) | owner |
| IPC | JSON-RPC 2.0 over a Unix socket + event stream | **(call)** |
| Settings tiers | Admin settings (Touch ID / KWallet unlock) vs per-agent overrides | **(call)** |
| Remote model | Same daemon runs on the remote host, local app connects over SSH | **(call)** |
| AWS attribution | `SourceIdentity` / session tags per agent | **(call)** |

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
    OP[1Password Agents vault]; KC[Keychain / KWallet]; SSO[AWS SSO]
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
| **Switchyard Core** (`switchyard-core`) | The Rust daemon on my machine. Runs as a launchd agent on macOS and a systemd user unit on Linux. Owns agents, tasks, worktrees and scratch folders, the secrets broker, intake pollers, notifications and the SQLite store. |
| **Switchyard Runner** (`switchyard-runner`) | The remote execution component on a remote Debian/Ubuntu host. Makes worktrees and scratch folders there, hands launches to the terminals that ssh opens, and forwards credential-helper and hook calls back to Core over the SSH tunnel. Holds no secrets, no intake and no policy store **(call)**. |
| **Switchyard Policies** | The guardrails and permissions layer inside Core: policy profiles, capability rules (allow / ask / block), admin vs per-agent settings, approvals, and the generators that turn a policy into Claude Code permissions + hook and Codex sandbox / approval config. |
| **`yard`** | The CLI over Core's API: `yard attach <agent>`, `yard approve`, `yard new`, `yard host add`, and the hook / credential-helper entry points that agents call. |

### 4.2 Terminal model

An agent is the CLI itself, running directly in the terminal that shows it, with nothing in between. The app opens a terminal on `yard run <session-id>`; that process asks Core for the launch (arguments, environment, folder), starts Claude Code or Codex on its own pty and reports how it ends. For a remote host the terminal runs `ssh -t`, and `yard run --host` does the same there with the Runner. The full design is in `docs/direct-terminal.md`; the methods are in `docs/api.md`, "Direct terminal". This gives:

- the same mechanism on Mac, KDE, GNOME and remote hosts;
- exactly the interface of the CLI, drawn by the CLI;
- agents that survive a restart of Core, but not of the app: quitting stops them, and they come back with their conversation when the app opens again;
- one place per agent: `yard attach` moves it to any plain terminal, stopping it where it was.

Switchyard draws nothing inside the terminal, types nothing into it and adds no input field of its own. A gated action can be answered in the app's approval banner, notification or menu bar / tray, and with Claude Code also in its own prompt in the terminal. Both go through Core, which records the decision.

Core knows whether an agent is running, idle or waiting for input from the agent's own hook events, never from what is on the screen.

**Reopening.** After a quit, a reboot or a crash, Core offers unfinished agents again with the CLI's own resume feature (`claude --resume`, `codex resume`) in the same workspace and under the same policy. The app reopens on the agent and tab that were last open.

### 4.3 IPC (call)

JSON-RPC 2.0 over a Unix domain socket (`$XDG_RUNTIME_DIR/switchyard.sock` / `~/Library/Application Support/Switchyard/core.sock`), with a subscription stream for events (session state changes, approval requests, inbox updates). Simple to implement from Swift and Qt without pulling gRPC into either client. Socket permissions 0600; the daemon checks the peer UID.

## 5. Data model

| Entity | Key fields |
|---|---|
| SourceItem | source (jira/github/slack), external id, URL, title, body snapshot, status, seen/dismissed |
| Task | id, title, source item, repo, host, created, state |
| Session (shown as "agent") | id, name, source item (optional; none = manual), agent (claude/codex), host, workspace kind (worktree / folder / scratch), path, branch, graduated-to path, policy profile, overrides, state, started/ended, token usage |
| PolicyProfile | name, capability rules (allow / ask / block), admin-locked flags, cred bindings |
| Approval | session, capability, request detail, decision (once/this agent/always/deny), answered from (app / terminal), by, at |
| CredentialBinding | name, kind (aws-role / 1password / keychain / kwallet / env), reference, TTL, visibility (helper-only / env-visible) |
| Host | name, SSH target, daemon version, status |
| RepoConfig | path, default base branch, default agent, default policy, worktree root |
| Note | session, kind (plan / decision / summary), body, exported-to-Obsidian flag |

## 6. Agent lifecycle

```mermaid
stateDiagram-v2
  [*] --> Inbox
  [*] --> Preparing: New agent (blank)
  Inbox --> Preparing: Send to agent
  Preparing --> Planning: worktree + branch + brief ready
  Planning --> WaitingOnMe: plan ready
  WaitingOnMe --> Running: plan approved / gated action approved
  Running --> WaitingOnMe: gated action / question / creds expired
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
3. Suggest an agent (Claude Code or Codex) and a policy profile from the repo config and task type; I confirm or change.
4. Start the agent with a plan-first prompt. The agent moves to **Waiting on me** with the plan.
5. After I approve the plan, the agent works.

### 6.2 Start a blank agent

"New agent" in the toolbar (⌘N / Ctrl+N) starts an agent with no ticket, PR or thread behind it. The sheet asks for:

- **Name** — free text; defaults to "Untitled agent".
- **Workspace**, one of:
  - **Repo + worktree** — a new worktree of a chosen repo on its own branch (default `scratch/<date>-<n>`).
  - **Existing folder** — runs in a chosen folder as-is, with no worktree; the sheet warns that edits land directly in that folder.
  - **Empty scratch folder** — `~/switchyard/scratch/<id>` with `git init`, so the Diff tab works.
- **Agent, policy, host** — as for sourced agents.
- **First prompt** — optional; empty means the agent starts at a blank terminal.
- **Plan first** — follows a separate admin default for blank agents, off by default (and skipped if there is no first prompt).
- **Remote control** (Claude only) — on by default (Settings); starts Claude Code with `--remote-control`, so the owner can follow and steer the agent from claude.ai or the Claude app. It needs a claude.ai login on the computer the agent runs on, and while it is on Anthropic stores the conversation. A Claude Code that does not know the flag is started without it and the agent's known gaps say so. `yard new --remote-control` / `--no-remote-control` set it for one agent.

Blank agents get the same policy, credentials and CLAUDE.md / AGENTS.md rules as any other. Their source shows as "Manual". "Link to ticket…" attaches a source later, which enables the comment-back finish step.

### 6.3 Scratch agents: graduate or discard

A scratch agent ends one of two ways:

- **Graduate to repo** — the agent moves the scratch folder to a new local repo (default `~/IdeaProjects/<name-slug>`, location editable), keeps the git history and makes an import commit. It becomes an ordinary repo-backed agent. Adding a remote, creating a GitHub repo or pushing are separate steps under the normal policy (gated by default) **(call)**.
- **Finish & discard** — the agent ends and the scratch folder is deleted. Many scratch agents end this way: temporary work that never needs a repo.

The draft-PR and comment-back finish steps don't apply to a scratch agent unless it graduates and/or gets a source linked.

### 6.4 Finish a task

Each step is optional, with defaults in admin settings:

- open a draft PR linked to the source;
- comment on the Jira ticket / GitHub issue / Slack thread with a summary and PR link (as me, tagged "🤖 via Switchyard");
- remove the worktree once the PR is merged or the ticket is closed;
- export the agent's plan, decisions and summary to Obsidian.

## 7. Intake

- The daemon polls each source on an interval (default 2 min **(call)**) into the **Inbox**. Nothing starts automatically; I pick what goes to an agent.
- **Jira:** open issues assigned to me (JQL editable in settings, default `assignee = currentUser() AND statusCategory != Done`).
- **GitHub:** PRs requesting my review; my PRs with failing checks or new review comments; issues assigned to me.
- **Slack:** messages mentioning me; my saved items; any message I react to with a trigger emoji (default `:robot_face:`).
- Intake uses direct APIs with my tokens (Jira API token, GitHub token, Slack user token) stored in Keychain / KWallet.
- Agents use MCP servers (Atlassian, GitHub, Slack) for lookups while they work, under the same policy.
- Inbox items show what changed since I last saw them and whether an agent is already working on them.
- **To verify early:** Slack's current API for saved items and the user-token scopes needed to read reactions.

## 8. Guardrails and policy

### 8.1 Capabilities

Policy is a set of capability rules, each with a mode: **allow**, **ask**, or **block**.

| Capability | Balanced default |
|---|---|
| Read/edit files inside the agent's worktree | allow |
| Run local commands inside the worktree | allow |
| Edit files outside the worktree | ask |
| `git commit` / push to the agent's own branch | allow |
| Open draft PRs | allow |
| Mark PR ready / request reviewers | ask |
| Push to main / protected branches, merge PRs | **block** |
| AWS read-only via agent role (non-prod and prod) | allow |
| AWS writes, non-prod | ask |
| AWS writes, prod | **block** |
| Terraform / Packer plan & validate | allow |
| Terraform apply | **block** |
| Use credentials via helpers | allow |
| Read raw secret values | **block** |
| Write-back comments to Jira / GitHub / Slack | allow (tagged) |
| Network to hosts outside the allowlist | ask |
| Install system packages | ask |

All of these are defaults, editable in admin settings. None are hardcoded.

### 8.2 Settings tiers (call)

- **Admin settings** — define profiles, defaults, which capabilities are blocked and which are approvable. Changing them requires local re-auth (Touch ID on macOS, KWallet unlock on KDE).
- **Per-agent overrides** — can only loosen what admin settings mark as approvable. A capability that admin settings block cannot be approved for an agent.

### 8.3 Approvals

When an agent hits an **ask** capability, it moves to **Waiting on me**, a native notification fires, and the approval card offers:

- **Allow once**
- **Allow for this agent**
- **Always** (adds an allow rule to the agent's policy profile; for admin-level profiles this needs re-auth)
- **Deny** (with an optional note sent back to the agent)

The same choices appear inside the terminal as the agent's own permission prompt (Claude Code: "1. Yes / 2. Yes, and don't ask again for this agent / 3. No"; Codex: "Yes / Yes, for this agent / No"). Whichever is answered first wins; the daemon records it.

Approvals are logged (agent, capability, detail, decision, where it was answered, time).

### 8.4 Enforcement layers

Rule files are guidance. Enforcement comes from four layers:

1. **Claude Code** — per agent, the daemon generates the settings for the worktree: permission allow/deny lists and a `PreToolUse` hook that calls `yard hook check`. The daemon evaluates the policy and returns allow, deny, or ask, and ask shows up as an approval card in the app.
2. **Codex** — per agent, the daemon sets the sandbox mode and approval policy (via a generated config profile), and limits writable roots to the worktree. Codex has fewer hook points, so credential scoping carries more weight here.
3. **Credential scoping** — the real backstop. The agent only ever holds credentials its policy grants: a read-only agent role by default, short-lived, and no prod write role at all unless a profile binds one. A blocked action fails at AWS / GitHub, whatever the agent tries.
4. **Server-side protection** — GitHub branch protection on main; agent tokens without merge rights; TerraDuckTel apply permission not granted to anything an agent can reach.

## 9. Secrets broker

### 9.1 Delivery

- **Credential helpers (preferred).** AWS: `credential_process = yard creds aws --session <id>` in a per-agent `AWS_CONFIG_FILE`. Git: `yard creds git` as the credential helper. Each call goes to the daemon, which checks policy every time.
- **Environment variables.** For simple API keys. Injected only into that agent's environment. These are **visible to the agent** (`env`, `echo $X`), so each binding has a visibility flag; high-value keys should use a helper or a local proxy instead **(call)**.

### 9.2 AWS

- The daemon uses my AWS SSO session to assume a dedicated **agent role** per account (e.g. `agent-readonly`, optionally `agent-dev-write`).
- Credentials last **15 minutes** and refresh automatically while the agent is active.
- Each AssumeRole sets `SourceIdentity` and session tags (`switchyard-agent=<id>`, `switchyard-user=pavel`) **(call)**. CloudTrail then shows which agent made each call, and the agent roles' trust policies can require those tags.
- When my SSO session nears expiry, the daemon sends a native notification asking me to log in again, and pauses affected agents cleanly instead of letting them fail.
- My personal profiles (`prod-admin`, `dev-admin`, …) are never exposed to an agent.

### 9.3 Other stores

- **1Password** — a service account with access only to a dedicated "Agents" vault.
- **macOS Keychain / KWallet** — for my own connector tokens (Jira, GitHub, Slack) and for bindings I add by hand. Accessed by the daemon, never handed to agents unless a binding says so.

### 9.4 Remote hosts

The local daemon is the only secrets broker. A remote agent's credential helpers call Switchyard Runner, which forwards the request over the SSH tunnel to the local daemon. Nothing is stored on the remote host. If my laptop is asleep, remote credentials expire within 15 minutes and the session pauses in **Waiting on me** with "credentials unavailable".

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
  - Skills & Plugins
  - Hosts
  - Settings
- **Toolbar**: search, **New agent**.
- **Focus pane** for the selected agent, with tabs:
  - **Terminal** — the agent's own CLI (Claude Code or Codex), live and interactive
  - **Brief** — the task brief and source link
  - **Plan** — the agent's plan with Approve / Request changes
  - **Diff** — changes in the worktree vs base branch
  - **Approvals** — pending and past approval requests for this agent
  - **Rules** — effective CLAUDE.md / AGENTS.md
  - **Info** — agent, host, branch, policy, overrides, credentials in use, tokens and cost
- **Header** of the focus pane: task title, source link (or "Manual" + Link to ticket…), agent badge, host, policy profile, state. Scratch agents also show **Graduate to repo…** and **Finish & discard**.

**Terminal first.** The live terminal takes most of the window. Everything else is compressed above it: one header row (key, title, agent, host, policy, state), an approval or plan banner of one row only when needed, and one row with the tabs plus branch and source. Notifications auto-dismiss after a few seconds so they never sit on top of the controls.

### 12.2 macOS specifics

- SwiftUI `NavigationSplitView` with source-list sidebar, toolbar, and unified title bar.
- Menu bar extra with "Waiting on me" count; clicking shows pending approvals with Allow / Deny.
- Notifications with action buttons via `UNUserNotificationCenter`.
- Touch ID for admin settings.
- Ghostty's terminal library (drawn by the GPU) running `yard attach`. It takes font, size, colours and cursor from the default profile of Terminal.app, light or dark, and never reads a Ghostty configuration. It runs any program given as arguments, environment and folder, keeps reading while it is hidden, and ends the program with everything it started when it is closed. The library is built from a pinned Ghostty release by `apps/macos/scripts/build-ghostty.sh`.

### 12.3 KDE specifics

- Kirigami `ApplicationWindow` with a global drawer / sidebar and page rows, Breeze styling.
- Tray icon (KStatusNotifierItem) with "Waiting on me" count.
- KNotification with actions for approvals.
- KWallet unlock for admin settings.
- Konsole KPart running `yard attach`.

### 12.4 GNOME specifics (call)

- libadwaita `AdwNavigationSplitView` with sidebar and header bar, following the GNOME HIG and the system light / dark setting.
- VTE terminal running `yard attach`.
- `GNotification` with action buttons for approvals.
- Tray icon through StatusNotifierItem where the desktop shows one (Ubuntu does by default; Debian's GNOME needs an extension). Without a tray, the sidebar count and notifications carry the waiting count.
- polkit prompt for admin settings; Secret Service (GNOME Keyring) for tokens.
- Supports Ubuntu 24.04+ and Debian 13+.

### 12.5 Screens

1. Inbox — sources, filters, items, "Send to agent".
2. Send-to-agent sheet (from the inbox) — repo, branch, agent, policy, host, brief preview.
2a. New agent sheet (blank) — name, workspace (repo / folder / scratch), branch, agent, policy, host, first prompt, plan first, remote control.
3. Agent — header row, banner when needed, tabs as above; terminal fills the rest.
4. Approval — one-row banner in the agent, the agent's own prompt in the terminal, a native notification, and the menu bar / tray popover.
5. Settings — General, Sources, Agents, Policies (admin), Credentials (admin), Hosts, Finish defaults, Obsidian export.

### 12.6 Skills & Plugins

- One list of skills and plugins for Claude Code and Codex, filtered by CLI, kind, scope and text.
- Detail: description, version, source, path, files, rendered SKILL.md or README, and which plugin a skill belongs to.
- Turn on or off, install from a marketplace, update, remove; add and remove marketplaces. Changes need admin unlock.
- Anything that runs code outside the sandbox (hooks, MCP servers) is flagged before install or enable.
- Each agent's Info tab lists the skills and plugins it sees.

## 13. Notifications

- Native notifications for: plan ready, approval needed, agent finished, agent failed, credentials expiring, SSO re-login needed.
- Menu bar / tray badge with the "Waiting on me" count.
- Clicking a notification opens the agent at the relevant tab.
- Notifications auto-dismiss after about 5 seconds, so they never cover controls for long; the menu bar / tray keeps the waiting count.

## 14. Knowledge and Obsidian export

- The app keeps its own store (SQLite): briefs, plans, decisions, summaries.
- Export writes Markdown notes into the vault, e.g. `Second Brain/Switchyard Logs/<YYYY-MM-DD> <agent name>.md`, with frontmatter (source, repo, branch, PR, agent) and links back. Path configurable.
- Export is manual or automatic when an agent finishes, per admin settings.

## 15. Cost visibility

- Per agent and per day: tokens and estimated cost for Claude Code and Codex.
- Source: the agents' own session logs and usage output (Claude Code transcripts under `~/.claude/projects`, Codex sessions under `~/.codex/sessions`). **To verify** which fields each currently exposes.
- Visibility only; no caps in v1.

## 16. Security model

| Threat | Mitigation |
|---|---|
| Agent runs a destructive AWS call | Read-only agent role by default; prod write roles not bound; CloudTrail attribution via SourceIdentity |
| Agent exfiltrates secrets | Helper-based creds; env-var bindings flagged visible; network allowlist with ask for unknown hosts |
| Prompt injection from tickets / Slack / PR text | Brief marks source content as untrusted; capabilities gated by policy, not by the agent's judgment |
| Agent edits outside its worktree | Claude Code permissions + hook; Codex writable roots |
| Agent pushes to main / merges | Blocked in policy; branch protection; token without merge rights |
| Another local process talks to the daemon | UDS 0600, peer UID check |
| Remote host compromise | No secrets stored remotely; short TTLs; per-agent creds |
| Settings tampered | Admin settings behind Touch ID / KWallet; approvals logged |

## 17. Tech stack

| Part | Choice |
|---|---|
| Daemon / CLI | Rust, tokio, rusqlite, serde, `git` CLI for worktrees **(call)** |
| AWS | aws-sdk-rust (SSO, STS) |
| 1Password | `op` CLI with service account token, or 1Password SDK |
| Keychain / KWallet | `security-framework` crate on macOS; Secret Service / KWallet D-Bus on Linux |
| macOS app | Swift 6, SwiftUI, libghostty, UserNotifications, LocalAuthentication |
| KDE app | Qt 6, QML, Kirigami, KF6 (KNotifications, KStatusNotifierItem, KWallet, KParts/Konsole) |
| GNOME app | Rust, gtk4-rs, libadwaita, VTE |
| Packaging | macOS: signed + notarized .pkg (+ Homebrew cask); Ubuntu, Debian and Kubuntu: .deb (+ Flatpak later) |

## 18. v1 scope (proposal)

**M1 — Core**
- Switchyard Core + `yard`, SQLite, agents in terminals, worktrees and scratch folders, Claude Code + Codex launch.

**M2 — Mac app**
- Sidebar + focus pane, terminal-first layout with the embedded CLI, New agent (blank, incl. scratch graduate / discard), Waiting on me, menu bar, notifications.

**M3 — Guardrails**
- Policy profiles in settings, Claude Code hook, Codex config, approvals.

**M4 — Secrets**
- AWS agent role + credential_process, git helper, 1Password Agents vault, Keychain.

**M5 — Intake**
- Jira, GitHub, Slack inbox; Send to agent; brief generation; finish actions.

**M6 — KDE app**
- Parity with Mac.

**M6b — GNOME app**
- Parity with Mac.

**M7 — Remote hosts**
- Switchyard Runner, SSH tunnel, brokered secrets.

**Later**
- Obsidian export polish, team profile sharing, cost history.

## 19. Open questions

1. Policy sharing for the team: export/import of profiles, or a shared source later (GUI-only today).
2. Can agents trigger a TerraDuckTel plan via its API and read the output?
3. Slack saved-items API and reaction scopes.
4. Should a running local agent be movable to a remote host?
5. Which env-var keys are acceptable as "visible", and which need a local proxy?
6. Agent IAM roles: which accounts, exact read-only permissions, and who owns them in Terraform.
7. Team rollout: does each engineer run their own daemon with their own SSO, or is there a shared host?
8. Graduation: default destination for graduated scratch agents (`~/IdeaProjects/<name>`?), and whether "Graduate" should also offer to create a GitHub repo in one step.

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
| Guardrails and permissions | Switchyard Policies |
| CLI | `yard` |

**Palette**

| Color | Hex | Use |
|---|---|---|
| Graphite | `#242424` | App icon background, terminal chrome, selected chips |
| Signal Orange | `#F57400` | The flag in the mark; primary buttons, badges, toggles, selection tint |
| Off-white | `#FAF9F6` | App backgrounds, mark on dark |
| Carbon Black | `#111111` | Wordmark, terminal background, text on Signal Orange |

Contrast rules: text on Signal Orange is Carbon Black, never white (white on `#F57400` is about 2.6:1). Orange *text* on light backgrounds uses a darker shade, `#A84F00`, for 4.5:1. Informational banners (plan ready) stay blue so they don't compete with approvals.

**Logo.** A Y-shaped switch — a straight track with a branch line leaving it — with a Signal Orange flag at the branch. The wordmark is "Switchyard" in a heavy geometric sans, black, or white on dark backgrounds. The app icon is the mark in Off-white on a Graphite rounded square with a thin rim; the favicon, for small sizes, has no rim and a larger mark.

![Switchyard logo](../branding/switchyard-logo.svg)

Files and which to use where: `branding/README.md`.

