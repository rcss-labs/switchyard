# Telemetry: what Switchyard knows, sent to the owner's collector

**Status.** Proposed on 2026-12-26, reviewed the same day against the code, `docs/design.md`, `docs/api.md` and the official pages, and cut to a first version. The owner chose this integration and answered three questions (below). Items marked **(our call)** were decided in the review, as the owner asked: build what passes, without asking. The plan is `docs/superpowers/plans/2026-12-26-otel-export.md`.

**The owner's answers.**

1. A local collector with Grafana first, with one ready dashboard.
2. Names of agents, repositories and computers are off until switched on.
3. Tokens, cost and tool calls are left out when Claude Code or Codex send their own, with an overrule.
4. Tests run against a real OpenTelemetry collector in a container.

**Why.** Only Switchyard knows all agents at once: which worked, which waited for the owner and how long, and why. Today that stays in the app, for 30 days at most. Switchyard sends its figures to a collector of the owner in the OpenTelemetry protocol (OTLP), and nothing that the AI tools already send.

**What the owner gets.** A page "Telemetry" in Settings: an address and a switch. One command starts a collector with Grafana on their computer, with a dashboard that shows working and waiting time, tokens, cost, tool calls, subagents, failures and limits of all agents. They can read what would leave before it leaves.

## Goals

- Off until the owner switches it on.
- An agent is never slower or stopped because of telemetry, also when the collector is away.
- No text of the owner's work leaves: see "Safety".
- Nothing is sent twice: what Claude Code or Codex send themselves, Switchyard leaves out.
- No new crate in Core, and no secret: the first version has no header.

## Not goals

Charts in Switchyard itself. Switching on the telemetry of Claude Code or Codex: agents run as in the owner's own terminal. Telemetry about Switchyard for its developers; there is none. Whole-computer figures and the agents' share of them, which a collector's host receiver does better. Sending from the Runner. Logs.

**Later, not in the first version (our call).** Each was in the proposal and is cut because the owner's first target is a collector on their own computer:

- **Traces** (a span for each turn, with a queue file for the time the collector is away). The dashboard needs none, they would need Tempo and a file on disk, and "not twice" is unclear against Claude Code's own beta traces. The turn's length and its number of tool calls are metrics instead.
- **A header, and the ready choices Grafana Cloud, Honeycomb and Datadog.** A service on the internet is reached through the owner's collector. So there is no key store entry, no `telemetry.set_header`, and nothing secret that could leak.
- **Sums since the last send** (only Datadog needs them; a collector can convert).
- **"Show what was sent"**, a notification and an event. The page shows the last answer and asks Core while it is open.
- **Pull request counts and the agents' CPU and memory.**

## What exists today

**Core records** (seen in the code, 2026-12-26): every change of an agent passes `Engine::emit_session`, which already tells the timeline; `hook.event` brings `UserPromptSubmit`, `PostToolUse`, `PostToolUseFailure` (with `tool_name`), `SubagentStart`, `Stop`, `StopFailure` and `Interrupt`, also from hosts; tokens and estimated cost are in the store by agent, day and model, read from the tools' logs, also from hosts; `limits.get` knows the limits. No hook runs before a tool, so Core knows no tool's duration.

**Claude Code sends itself** when `CLAUDE_CODE_ENABLE_TELEMETRY=1` *and* an exporter is named: with `OTEL_METRICS_EXPORTER` the metrics `claude_code.token.usage`, `claude_code.cost.usage`, `claude_code.active_time.total` and counts of sessions, commits and pull requests; with `OTEL_LOGS_EXPORTER` the events, among them `claude_code.tool_result`. The variables can stand in the `env` of the user's or the managed settings file. In a repository's settings Claude Code ignores them, so a repository cannot switch telemetry on.

**Codex sends itself** when `[otel] exporter` in `config.toml` is not `none` (the default): events for API requests and tool calls (`codex.tool_result`), and token counts in `codex.sse_event`. It sends no cost.

**Neither knows:** the other agents, how long an agent waited for the owner and why, limits across agents, hosts.

## Approaches

| | Cost |
|---|---|
| **A. OTLP over HTTP with JSON, written by hand (chosen)** | No new crate: `reqwest` with `rustls` and `serde_json` are in Core. The preview shows exactly what is sent. |
| B. The crates `opentelemetry_sdk` and `opentelemetry-otlp` | Everything ready. Adds `prost` and the SDK to a lock file of 249 packages; the SDK batches by itself, so "exactly what leaves" is harder to show. Versions below 1.0. |
| C. OTLP over gRPC | Adds `tonic`, `prost` and HTTP/2 client code. Buys nothing: every collector takes HTTP. |

OTLP 1.12.0 names JSON as one of the two encodings over HTTP; the collector's OTLP receiver takes it on port 4318.

**Metrics only, as running totals (our call).** Small, no text, and what a dashboard needs. A running total needs no buffer: after a time without the collector, the next send carries everything.

## Names

The conventions for generative AI are in `open-telemetry/semantic-conventions-genai`. Its first release, v0.1.0 of 2026-11-21, has everything in the status **Development**, renamed metrics and removed attributes. Its agent span is `gen_ai.invoke_agent.internal` and its metrics describe the program that *is* the agent; Switchyard only watches one. So **(our call)**: every name is `switchyard.*`. No convention's name is used until it is stable, and the dashboard does not break when the conventions move.

**Resource:** `service.name = switchyard`, `service.version`, `service.instance.id` (a random id of the installation), `os.type`.

| Metric | Kind | By |
|---|---|---|
| `switchyard.agents` | gauge | `state`, `agent` |
| `switchyard.agent.time` | sum, seconds | `state` (`preparing`, `working`, `waiting`, `review`, `limit`), `agent` |
| `switchyard.wait.duration` | histogram, seconds | `reason` (`question`, `your_turn`, `terminal`, `interrupted`), `agent` |
| `switchyard.turn.duration` | histogram, seconds | `agent`, `outcome` (`ok`, `error`, `interrupted`) |
| `switchyard.turn.tool_calls` | histogram | `agent` |
| `switchyard.tool.calls` | sum | `tool`, `failed`, `agent` |
| `switchyard.subagents` | sum | `type`, `agent` |
| `switchyard.tokens` | sum | `type` (`input`, `output`, `cache_read`, `cache_write`), `model`, `agent` |
| `switchyard.cost` | sum, US dollars, described as estimated | `model`, `agent` |
| `switchyard.failures` | sum | `kind` (`turn`, `agent`), `agent` |
| `switchyard.limit.stops` | sum | `agent` |
| `switchyard.limit.used` | gauge, 0 to 1 | `agent`, `window` |

The collector's Prometheus writes these names with `_` for a dot and adds `_total`, `_seconds` or `_ratio` by kind and unit (`switchyard_agent_time_seconds_total`): the unit is part of the name. `docs/telemetry/collector-notes.md` has the unit to send and the name for each.

`agent` is the AI tool: `claude` or `codex`, or the word of a later kind. A turn is from the owner's message (`UserPromptSubmit`) to the agent's stop (`Stop`, `StopFailure`, `Interrupt`), of the agent itself and not of a subagent.

With "Names of agents" on, the figures of an agent carry `agent_name`; with "Repositories" `repository` (the last part of its path, `none` for an agent without one); with "Computers" `host`. Tokens and cost never carry them: they are by tool and model only. Without the switch a computer is `local` or `host`, and there is neither of the other two.

A total never goes down while Core runs: what a removed agent added stays in it. With "Names of agents" on, the series of a removed or renamed agent ends, and one that comes back under the name begins again with a new start time. After a restart of Core the totals begin again with a new start time, as OTLP says; a dashboard reads them with `increase()`. Prometheus ignores the start time unless it runs with `created-timestamp-zero-ingestion`; the collector of `compose.yaml` needs that flag, and a series' start time is the moment it appeared (see the notes).

## Not twice

**The rule.** For a tool that sends its own telemetry, Switchyard leaves out of that tool's agents exactly what the tool sends:

| The tool | Sends itself when | Switchyard leaves out |
|---|---|---|
| Claude Code | `CLAUDE_CODE_ENABLE_TELEMETRY` is on and `OTEL_METRICS_EXPORTER` names an exporter | tokens, cost |
| Claude Code | the same and `OTEL_LOGS_EXPORTER` names an exporter | tool calls, subagents |
| Codex | `[otel] exporter` is not `none` | tokens, tool calls. Cost stays: Codex sends none. |

Time, waits, turns, limits and failures are always sent: the tools do not have them.

**How Core knows (our call).** For Claude Code: the `env` of `~/.claude/settings.json` and Core's own environment. For Codex: `~/.codex/config.toml`. Core reads these keys and nothing else of the files, once for each send. It does not look at managed settings, at what a shell profile sets in a terminal, or at a host. The page shows the finding and why, and the owner can overrule it for each tool: "Send anyway" or "Leave out". On a host the same finding and the same overrule count, and the page says that Core could not look there.

## What the owner sees

**Settings, side menu: Telemetry.** The same page in the three apps, shown when Core has the capability `telemetry`.

```
 Telemetry                                              [off]
 Switchyard sends figures about your agents to a collector
 of yours. Nothing is sent to us.

 Address        http://localhost:4318
                A collector with Grafana on this computer: docs/telemetry.md

 Names                                    Without them: times, states, models
   [ ] Names of agents      [ ] Repositories
   [ ] Computers            [ ] Custom tools and subagent types

 The tools' own telemetry
   Claude Code   sends its own (settings.json: CLAUDE_CODE_ENABLE_TELEMETRY)
                 Tokens and cost left out        [By itself v]
   Codex         does not send its own           [By itself v]
                 On hosts Switchyard could not look.

 [Test]  [Show what would be sent]
 Last sent 14:05:10 · 212 figures · the collector said 200
```

- **Show what would be sent** builds the next request from the agents of now and shows it as text, with nothing sent. It works while the switch is off.
- **Test** sends one request without data and says what the collector answered. It works while the switch is off, for the address as it is saved.
- `yard telemetry status | preview | test` do the same in a terminal.
- A problem is one row on this page.

**The collector.** `docs/telemetry/compose.yaml` starts `grafana/otel-lgtm` (a collector, Prometheus and Grafana in one image, made for one computer and not for production) with a pinned tag, bound to this computer only, with the dashboard already in it.

## Data, calls and storage

**Recording.** `emit_session` and `hook.event` each hand what they have to a recorder in memory: one lock, a few additions, no file, no network, no waiting. It records also while the switch is off, so that the preview shows true figures; nothing leaves and nothing is written.

**Sending.** One task in Core, apart from everything else. Every 60 seconds, while the switch is on, it takes a copy of the recorder, reads tokens, cost and limits, and posts JSON to `<address>/v1/metrics`. 10 seconds for a request, at most 1 MB; a larger one is built again without the names of agents, and the page says so. Redirects are not followed and no proxy is used.

**Tokens.** The store has totals by agent, day and model; the sender adds the growth since it last looked. `<data>/telemetry.json` keeps the installation's id and what was counted, so a restart counts nothing twice and what agents used while Core was stopped is not lost. It is written only while the switch is on. Switching on counts from that moment, not the past.

**When the collector is away.** Nothing is kept on disk and nothing is lost but the points in between: the next send carries the totals. After a failure the next try comes after 60 seconds, doubling to 10 minutes, or when `Retry-After` says (at most 10 minutes). A partial success is not sent again.

**Storage.** Settings hold the switch, the address, the names and the overrules. No secret.

**Contract (all additive).**

- `Settings.telemetry {on, endpoint, names: {agents, repositories, hosts, custom_tools}, own: {claude, codex: "auto"|"send"|"leave"}}`. `settings.save` refuses an address that is not allowed.
- `telemetry.status {} -> {state: "off"|"ok"|"waiting"|"problem", problem?, last_sent_at?, last_answer?, figures, without_names, next_try_at?, tools: [{agent, sends_itself, why, leaves: string[]}]}`.
- `telemetry.preview {} -> {path, body}`; `telemetry.test {} -> {ok, answer}`.
- Capability `telemetry`. No event: a page asks `telemetry.status` while it is shown.
- A host's link reaches none of these.

## Safety

**Never sent, with no switch:** prompts, answers, texts of questions, plan steps, commands, arguments of tools, file names, paths, branch names, pull request titles and numbers, ticket ids, environment, account names, the owner's name or email, ids of agents and conversations.

**Sent only when switched on:** names of agents (often ticket titles), the folder name of repositories, names of computers, and names of tools and subagent types that are not in Core's fixed list of built-in ones. Without the switch such a tool is `custom`. At most 200 different custom names are kept; the rest are `other`.

**Always sent when on:** a random id of the installation, times, states, reasons, model names, names of built-in tools, counts, tokens, estimated cost, Switchyard's version, the operating system's name.

**The address.** `https`, or plain `http` to this computer (`localhost` or a loopback address). No user name or password in it. Redirects are not followed.

**What is no barrier.**

- Names off is not secrecy. Times, models and the number of agents tell much about a working day to whoever runs the collector.
- Switchyard cannot tell who is behind the address. A program running as the owner, an agent too, can change the setting, as it can change every other setting.
- The preview shows what Switchyard sends, not what Claude Code or Codex send themselves.
- The collector of `docs/telemetry/compose.yaml` listens on this computer only and its Grafana lets whoever reaches it in as Admin, with no login.

## Failures

| What happens | What the owner sees |
|---|---|
| No answer, 408, 502, 503, 504 | "The collector does not answer. The figures are kept; next try 14:06." |
| 401, 403 | "This collector asks for a login, and Switchyard has none to give yet. Use a collector on this computer." |
| 404 | "This address takes no OTLP. It should end before `/v1/…`." |
| 400, 415 | "The collector did not accept the data: TEXT." |
| 429 | "The collector asks to slow down. Next try 14:20." |
| Partial success | "The collector dropped 3 of 212 figures: TEXT." |
| An address not allowed | "Use https, or http to this computer." Not saved. |

TEXT is the collector's, cut to 200 characters and shown as plain text. After every failure Core tries again at the slower pace, with the totals of then.

## Tests

- **A real collector in a container, every night and by hand** (`scripts/telemetry-real.sh`, the workflow `otel.yml`): the image of `docs/telemetry/compose.yaml`. Core with a fake agent sends; the test then finds every metric of the table in the collector's Prometheus with the expected value, and every query of the dashboard gives a row.
- **A stand-in**, a small HTTP listener in the test, for what a real collector does not do on demand: every answer of the table, no answer at all, a redirect.
- **Shape:** numbers of 64 bits as strings, enums as numbers, running totals marked as such.
- **Nothing private:** an agent whose prompt, answer, question, command, file, path, branch, repository, name, host, MCP tool and subagent type each hold a marker word. With defaults no marker is in any request or preview or in `telemetry.json`. Each switch lets through its own marker only.
- **No delay:** with a stand-in that never answers, `hook.event` is as fast as with telemetry off.
- **Away and back:** the totals arrive whole. **Restart:** tokens neither twice nor lost.
- **Not twice:** each row of the table, each overrule, a host.
- **Off:** no connection and no file; the preview still works.

**Done when** those pass and the owner has seen their own agents on the dashboard.

## A Grafana dashboard

**Yes, one.** `docs/telemetry/grafana-dashboard.json`: agents by state, working and waiting time, waits by reason, turns, tokens and cost by model, tool calls, failures, limits. It is put into the collector's Grafana by `compose.yaml`, and can be imported into another Grafana by hand.

## Facts

Checked on 2026-12-26 (the review read the pages again):

- OTLP 1.12.0, JSON encoding, which answers to try again after, partial success: <https://opentelemetry.io/docs/specs/otlp/>
- GenAI conventions, v0.1.0 of 2026-11-21, Development; the span is `gen_ai.invoke_agent.internal`: <https://github.com/open-telemetry/semantic-conventions-genai> (`docs/gen-ai/invoke-agent.md`, the release notes)
- Claude Code, variables, metrics, events, settings files: <https://code.claude.com/docs/en/monitoring-usage>
- Codex, `[otel]`, default `none`, events with token counts: <https://learn.chatgpt.com/docs/config-file/config-advanced>
- The collector takes JSON on port 4318: <https://github.com/open-telemetry/opentelemetry-collector/blob/main/receiver/otlpreceiver/README.md>
- `grafana/otel-lgtm`, its ports, its folder for dashboards, "for development, demo and testing": <https://github.com/grafana/docker-otel-lgtm>

## Not verified

The trial of 2026-12-26 (`docs/telemetry/collector-notes.md`) settled: Prometheus names the metrics with underscores and suffixes by unit; a request without data is answered 200; the newest tag of `grafana/otel-lgtm` is 0.44.0 and it serves Prometheus on 9090. It also found that a 200 does not mean stored, and that its Grafana needs no login.

- That Claude Code started from an app's terminal sees the same environment as Core. Where it does not, the finding is wrong and the overrule is the remedy.
- No size was measured: "no new crate" is from the lock file, not a build.
