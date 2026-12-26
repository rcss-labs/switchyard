# Telemetry: what Switchyard knows, sent to the owner's collector

**Status.** A proposal of 2026-12-26. Nothing is built and nothing is decided by the owner yet, except that this integration was chosen. Items marked **(call)** are the designer's.

**Why.** Only Switchyard knows all agents at once: which worked, which waited for the owner and how long, where, at what cost. Today that stays in the app, for 30 days at most. The owner has a place for figures (Grafana, Honeycomb, Datadog). Switchyard sends its figures there in the OpenTelemetry protocol (OTLP), and nothing that the AI tools already send.

**What the owner gets.** A page "Telemetry" in Settings: an address, a header, a switch. From then on their own dashboards show working and waiting time, tokens, cost, tool calls, subagents, failures and limits of all agents. They can read every byte that leaves, before and after.

## Goals

- Off until the owner switches it on.
- An agent is never slower or stopped because of telemetry, also when the collector is away.
- No text of the owner's work leaves: see "Safety".
- Nothing is sent twice: what Claude Code or Codex send themselves, Switchyard leaves out.
- No new crate in Core.

## Not goals

Charts in Switchyard itself. Switching on the telemetry of Claude Code or Codex, or giving them the header: agents run as in the owner's own terminal. Telemetry about Switchyard for its developers; there is none. Whole-computer figures, which a collector's host receiver does better. Sending from the Runner. Logs, in the first version.

## What exists today

**Core records** (seen in the code, 2026-12-26): every agent's states with their time (`session_states`); in `timeline.jsonl`, kept 30 days, the waits for the owner with their reason, subagents, limit stops and pull request states; tokens and estimated cost by day, agent and model, read from the tools' logs, also from hosts; hook events with the name of each tool used; limits; this computer's load by agent, in memory. No hook runs before a tool, so Core knows no tool's duration.

**Claude Code sends itself**, with `CLAUDE_CODE_ENABLE_TELEMETRY=1`: metrics for tokens, cost, active time, sessions, commits and pull requests; events for tool results, API requests and finished subagents; as a beta, traces with a span for each prompt, model request and tool. Every record has `session.id`.

**Codex sends itself**, when `[otel]` names an exporter: events and metrics for API requests and tool calls.

**Neither knows:** the other agents, how long an agent waited for the owner and why, limits across agents, pull requests, hosts, the agents' share of the computer.

## Approaches

| | Cost |
|---|---|
| **A. OTLP over HTTP with JSON, written by hand (recommended)** | No new crate: `reqwest` with `rustls` and `serde_json` are in Core. The preview shows exactly what is sent. A service that takes only Protobuf needs the owner's collector in between. |
| B. The crates `opentelemetry_sdk` and `opentelemetry-otlp` (0.33.1) | Everything ready. Adds `prost` and the SDK to a lock file of 249 packages; the SDK batches by itself, so "exactly what leaves" is harder to show. Versions below 1.0. |
| C. OTLP over gRPC | Adds `tonic` (0.14), `prost` and HTTP/2 client code. Buys nothing here: Grafana Cloud, Honeycomb, Datadog and every collector take HTTP. |

OTLP 1.12.0 names all three signals stable and JSON as one of the two encodings over HTTP. Honeycomb, Datadog and the collector take JSON.

**Which signals first (call).**

1. **Metrics first.** Small, no text, and what a dashboard needs. With running totals nothing is lost while the collector is away.
2. **Traces second.** One trace for each turn of an agent, with the waits inside it: where the time went.
3. **Logs not now.** A failure, a limit stop or a pull request event is a counter and a span status.

## Names

The conventions for generative AI moved to their own repository, `open-telemetry/semantic-conventions-genai`. Its first release, v0.1.0, is of 2026-11-21. Everything in it has the status **Development**, and that release renamed metrics and removed attributes. So **(call)**:

- Where a convention says exactly what Switchyard measures, its name is used: the span `invoke_agent` with `gen_ai.operation.name`, `gen_ai.agent.invocation.root`, `gen_ai.agent.name`, `gen_ai.conversation.id` and `error.type`; the metrics `gen_ai.invoke_agent.duration` and `gen_ai.invoke_agent.tool_calls`; the attributes `gen_ai.tool.name` and `gen_ai.request.model`.
- Everything else is `switchyard.*`. Tokens do **not** get the convention's client metric names: those are for the program that calls the model, and Switchyard only reads a log.
- The version followed is one constant, sent as the schema address and shown on the page.

**Metrics** (resource: `service.name = switchyard`, its version, a random id of the installation):

| Name | Kind | By |
|---|---|---|
| `switchyard.agent.time` | sum, seconds | state (`worked`, `waited`, `your_turn`, `review`, `limit`), tool |
| `switchyard.agents` | gauge | state |
| `switchyard.wait.duration` | histogram | reason |
| `gen_ai.invoke_agent.duration`, `.tool_calls` | histograms | tool, `error.type` |
| `switchyard.tool.calls` | sum | `gen_ai.tool.name`, failed |
| `switchyard.tokens` | sum | type, model |
| `switchyard.cost` | sum, US dollars, described as estimated | model |
| `switchyard.subagents`, `.failures`, `.limit.stops`, `.pull_requests` | sums | type or event |
| `switchyard.limit.used` | gauge | tool, window |
| `switchyard.agents.cpu`, `.memory` | gauges | this computer only |

No metric carries an agent's id: that keeps the series few, which Datadog bills. With "Repositories" on they carry the repository.

**Traces.** A turn is from the owner's message to the agent's stop. Its span is `invoke_agent`, with the agent's id, the tool, local or host, the number of tool calls and, for a stop failure, an error. Children: `invoke_agent` for each subagent, and `switchyard.wait` with its reason for each time the agent asked the owner within the turn. The time the owner took before the turn is an attribute. There are no tool spans: Core has no start time for them.

`gen_ai.conversation.id` is the CLI's conversation id, the same value as Claude Code's `session.id`, so the owner can join the two in their service.

## Not twice

**The rule.** For a tool that sends its own telemetry, Switchyard leaves out tokens, cost, tool calls and subagent spans of that tool's agents. It still sends time, waits, turns, limits and failures, which the tool does not have.

**How Core knows (call).** Claude Code sends itself when `CLAUDE_CODE_ENABLE_TELEMETRY` is set in the environment Core builds for the agent or in the `env` of the owner's settings file; Codex when `[otel] exporter` in its configuration is not `none`. Core reads these two things and nothing else of them. The page shows the finding and why, and the owner can overrule it for each tool. On a host Core cannot look: there it sends, and the page says so.

## What the owner sees

**Settings, side menu: Telemetry.** The same page in the three apps.

```
 Telemetry                                              [off]
 Switchyard sends figures about your agents to a collector
 of yours. Nothing is sent to us.

 Send to        [Local collector v]  Grafana Cloud · Honeycomb · Datadog · Other
 Address        http://localhost:4318
 Header         Authorization        ••••••••            [Change]
 Sums           (•) running totals   ( ) since the last send
 Also send      [x] Turns of agents (traces)

 Names                                    Without them: ids, times, models
   [ ] Names of agents      [ ] Repositories
   [ ] Computers            [ ] Custom tools and subagent types

 The tools' own telemetry
   Claude Code   sends its own (CLAUDE_CODE_ENABLE_TELEMETRY)
                 Tokens, cost and tool calls left out   [Send anyway]
   Codex         does not send its own

 [Test]  [Show what would be sent]  [Show what was sent]
 Last sent 14:05:10 · 212 figures, 3 turns · nothing waiting
 Follows GenAI conventions 0.1.0 (in development)
```

- **A service** fills the address pattern, the header's name and the kind of sums: Datadog drops running totals without saying so.
- **Show what would be sent** builds the next requests from the agents of now and shows them as text, with nothing sent. It works while the switch is off.
- **Show what was sent** lists the last 20 requests as they went, with the service's answer. The header's value is in neither.
- **Test** sends one request without data and says what the service answered.
- `yard telemetry status | preview | sent | test` do the same in a terminal.
- A problem is one row on this page and one notification, not one for each attempt.

## Data, calls and storage

**Sending.** One task in Core, apart from everything else. Every 60 seconds it posts JSON to `<address>/v1/metrics`, and finished turns to `/v1/traces`. 10 seconds for a request, at most 1 MB.

**Feeding it.** The places that already record hand a small value to a channel that never blocks. When it is full the value is dropped and counted. No hook, no database write and no agent waits for it.

**Tokens.** The usage reader gives totals for a day, agent and model; the exporter sends the growth. A small file `<data>/telemetry.json` keeps what was counted, so a restart counts nothing twice.

**When the collector is away.**

- Running totals need no buffer: the next send carries everything. Sums since the last send are added up until one succeeds.
- Finished turns wait in `<data>/telemetry-queue.jsonl`: at most 8 MB and 24 hours, the oldest go first. The page says how many wait and how many were dropped.
- Retries follow OTLP: only after 408, 429, 502, 503, 504 or no answer, with `Retry-After` when given, else from 5 seconds doubling to 10 minutes. A partial success is not sent again.

**Storage.** Settings hold the address, the header's *name* and the switches. The header's value is in the key store, service `switchyard-telemetry`, like a connector's token.

**Contract (all additive).**

- `Settings.telemetry {on, service, endpoint, header_name, sums: "cumulative"|"delta", traces, names: {agents, repositories, hosts, custom_tools}, own: {claude, codex: "auto"|"send"|"leave"}}`.
- `telemetry.status {} -> {state, problem?, last_sent_at?, waiting_turns, dropped, tools: [{agent, sends_itself, why?}], conventions}`; event `telemetry_changed`.
- `telemetry.set_header {value}` (never read back), `telemetry.test {}`, and `telemetry.preview {}`, `telemetry.sent {}` answering `[{at?, path, body, answer?}]`.
- Capability `telemetry`.

## Safety

**Never sent, with no switch:** prompts, answers, texts of questions, plan steps, commands, arguments of tools, file names, paths, branch names, pull request titles and numbers, ticket ids, environment, account names, the owner's name or email.

**Sent only when switched on:** names of agents (often ticket titles), repositories, computers, and of MCP tools and subagent types that are not built in. Without the switch a computer is `local` or `host`, and such a tool is `custom`.

**Always sent when on:** random ids of agents and of the installation, times, states, reasons, model names, names of built-in tools, counts, tokens, estimated cost, Switchyard's version, the operating system's name.

**The address.** `https` only; plain `http` only to this computer. Redirects are not followed, so the header cannot be carried elsewhere.

**What is no barrier.**

- Names off is not secrecy. Times, models and the number of agents tell much about a working day to whoever runs the service.
- Switchyard cannot tell who is behind the address.
- The key store protects the header from other accounts, not from a program running as the owner.
- The preview shows what Switchyard sends, not what Claude Code or Codex send themselves.

## Failures

| What happens | What the owner sees |
|---|---|
| No answer, 502, 503, 504 | "The collector does not answer. 14 turns are waiting; figures are kept." |
| 401, 403 | "The collector refused the header. Nothing is sent until you change it." |
| 404 | "This address takes no OTLP. It should end before `/v1/…`." |
| 400, 415 | "The collector did not accept the data: TEXT." That kind stops. |
| 429 | "The collector asks to slow down. Next try 14:20." |
| Partial success | "The collector dropped 3 of 212 figures: TEXT." |
| The queue is full | "The oldest 40 turns were dropped after 24 hours without the collector." |
| The key store is locked | "The key store does not give the header." |
| An address not allowed | "Use https, or http to this computer." Not saved. |

## Tests

- **A local stand-in**, a small HTTP listener in the test, never a real service. It plays every answer of the table.
- **Shape:** valid OTLP JSON: ids as hex, enums as numbers.
- **Nothing private:** an agent whose prompt, answer, question, command, file, path, branch, repository, name, host and MCP tool each hold a marker word. With defaults no marker is in any request, preview or queue file. Each switch lets through its own marker only.
- **The header:** not in logs, preview, "what was sent", errors, the queue file, an agent's environment or a redirect.
- **No delay:** with a stand-in that never answers, `hook.event` is as fast as with telemetry off.
- **Away and back:** totals arrive whole, turns arrive once, the queue keeps its limits. **Restart:** tokens neither twice nor lost.
- **Not twice:** each way a tool is found to send itself, the overrule, a host.
- **Off:** no connection, no queue file; the preview still works.
- **A real receiver, once a release:** the OpenTelemetry Collector in a container with a pinned tag takes what Core sends.

**Done when** those pass and the owner has seen their own agents in their own service.

## A Grafana dashboard

**Yes, one (call).** `docs/telemetry/grafana-dashboard.json`: agents by state, waiting time and its reasons, tokens and cost by model, tool calls, failures, limits. A file to import, not part of the app, checked against a local Grafana container with a pinned tag. None for Honeycomb or Datadog until the owner says they use them.

## Size

Eleven tasks. After task 1, tasks 2 to 10 can run side by side, except 4 after 3.

1. `crates/proto`: settings, types, capability. Shares `model.rs`, `rpc.rs` and `docs/api.md` with all other work.
2. Core, new `engine/telemetry/`: OTLP shapes, sender, queue, retries.
3. Core: the recorder, and one line in each of `hooks.rs`, `sessions.rs`, `timeline_log.rs`, `usage.rs`, `limits.rs`, `pulls.rs`, `machine/sampler.rs`. Shared with agent servers.
4. Core: turns as traces.
5. Core: finding the tools' own telemetry (`tool_files`, `agent_env.rs`).
6. `crates/secrets`: the header in the key store (`stores.rs`, shared with connectors).
7. `yard telemetry` (`commands.rs`).
8. to 10. The page in KDE, GNOME and macOS; each shares its Settings menu with the other integrations.
11. The dashboard, `docs/telemetry.md`, the receiver test.

## Calls I made

Metrics first, traces second, no logs. JSON by hand. One trace for a turn, not for an agent: an agent can live for days and a span is sent only when it ends. Own names beside the convention's. Leaving out by itself what a tool sends. All names off at first. Running totals unless the service says otherwise. 60 seconds; 8 MB and 24 hours. No agent id on metrics. One header. A dashboard for Grafana only.

## Facts

Checked on 2026-12-26:

- OTLP 1.12.0: <https://opentelemetry.io/docs/specs/otlp/>
- GenAI conventions, v0.1.0 of 2026-11-21, all Development: <https://github.com/open-telemetry/semantic-conventions-genai> (`docs/gen-ai/invoke-agent.md`, `CHANGELOG.md`)
- Claude Code: <https://code.claude.com/docs/en/monitoring-usage>
- Codex: <https://learn.chatgpt.com/docs/config-file/config-advanced>
- Datadog, JSON, `dd-api-key`, sums since the last send: <https://docs.datadoghq.com/opentelemetry/setup/otlp_ingest/metrics/>
- Honeycomb, JSON, `x-honeycomb-team`: <https://docs.honeycomb.io/send-data/opentelemetry/>
- Grafana Cloud: <https://grafana.com/docs/grafana-cloud/send-data/otlp/send-data-otlp/>
- The collector takes JSON on port 4318: <https://github.com/open-telemetry/opentelemetry-collector/blob/main/receiver/otlpreceiver/README.md>
- Crate versions from crates.io; Core's crates from this branch.

## Not verified

- That Grafana Cloud's gateway takes JSON and not only Protobuf, and the form of its header. If not, a collector in between, or approach B.
- Which kind of sums Honeycomb prefers.
- That every service answers a request without data with 200.
- Whether Codex sends token counts itself.
- That Claude Code's `session.id` always equals the conversation id Core holds, also after `/clear`.
- How each service renames metrics, which the dashboard depends on.
- Whether telemetry set by managed settings can be found by Core.
- No size was measured: "no new crate" is from the lock file, not a build.
