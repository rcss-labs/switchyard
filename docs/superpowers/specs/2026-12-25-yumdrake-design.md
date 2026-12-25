# Yumdrake: failed runs in the Inbox, and tools for agents

**Status.** Approved by the owner on 2026-12-25. Read by a second reader against the code; the six gaps they found are settled below.

**Why.** Switchyard follows work up to the merge, the tag and the release. What happens in a deploy is in Yumdrake, where
no agent looks. The owner wants agents to get information from Yumdrake, open other agents and operate deploys when
needed, and wants to find their own failed runs in the Inbox. (Owner, 2026-12-25.)

**Goals**
- An agent can answer "why did the staging deploy fail?" and, when asked, open an agent in the right repository to fix it.
- An agent can plan, start, cancel, re-run or restore a run when asked, as far as its Yumdrake token allows.
- The owner's own failed runs are in the Inbox, and one click starts an agent on one.

**Not goals.** Any change in Yumdrake. Approvals in the Inbox. A deploy panel, deploys on the Plan screen or the
Timeline. Installing or updating the Yumdrake CLI. More than one Yumdrake server.

**Must not happen**
- Someone else's failed run in the owner's Inbox.
- The token the owner gave Switchyard for the Inbox in the environment of an agent.
- Text that Yumdrake's data policy keeps from AI assistants sent to one by Switchyard itself.

## Approaches

| | Trade-off |
|---|---|
| **A. Yumdrake's own CLI (chosen by the owner)** | Every command works, and new ones need no Switchyard release. The CLI must be on each computer, and an agent can see its token. |
| B. `yard yumdrake …` through Core | The token never reaches an agent. Rebuilds and maintains a second Yumdrake CLI. |
| C. An MCP server | Described tools. The same rebuilding as B, plus setup in Claude Code and Codex. |

The Inbox does not use the CLI: Core asks Yumdrake's API, as it does for Jira and GitHub.

## Decided by the owner

- Yumdrake is not changed. Agents use its CLI.
- The Inbox shows only the user's own failed runs. There is no option for everybody's. The source can be switched off.
- Tests and mock-ups that need AWS use Floci.

Everything else below is a proposal, for the owner to correct.

## Two logins

| Connector | Token | Used by | Needs |
|---|---|---|---|
| `yumdrake` | the owner's: limited, read-only | Core, for the Inbox | `view_logs` for the log in a brief |
| `yumdrake_agents` | of a Yumdrake `service` user | agents, as `YUMDRAKE_TOKEN` | whatever agents may do; read-only to begin with |

They are separate because Yumdrake does not let a person approve a run they started (except a global admin, where the job
names no approvers), and because runs that agents start should not count as the owner's. Each works without the other.
Making a service user and its token takes a global admin in Yumdrake.

The very same token in both places is refused (`GET /api/v1/me`, same `token.id`): "Agents need a token of their own." Another token of
the same person (same `id`) is accepted, for an owner who has no service user, and the card says:
"Runs that agents start count as yours: they appear in your Inbox, and you may not be able to approve them."

## What the owner sees

**Settings, Sources: a Yumdrake card** with the states and buttons of the other cards (`connectors-design`).
- Form: Server, Your token, Agents' token (optional). Each token has a link to `<server>/cli`, the page where tokens are made,
  and one line that names what it needs. The agents' line says that a global admin mints it for a service user.
- Two lines tell the two logins: "Inbox: connected as NAME" and "Agents: connected as NAME, read-only" (or "may change things").
- The switch "Failed runs in the Inbox" is the source's switch. Off: nothing is polled; agents keep their access.
- When the CLI is not found on this computer: "The yumdrake command isn't installed here, so agents can't use it", with a
  link to the releases.
- Disconnect removes either login by itself.

**Inbox**

```
 Yumdrake                                                         14:05
 Deploy backends, staging                              [Failed, 3 of 4]
 ----------------------------------------------------------------------
 Run 4812 · started by you on the web · version 1.4.2
 What failed
   roll-backends / orders   tasks keep stopping, exit code 1
 [Start agent]  [Open in Yumdrake]
```

**Settings, Agents:** a switch "Tell agents how to open other agents", on at first, beside "Let agents state their plan".

## Failed runs in the Inbox

**Which.** Runs whose `requested_by` is the `id` of the owner's token, in state `failed`, `partially_succeeded` or
`needs_reconciliation`, made in the last 7 days. That includes runs of the owner's schedules and triggers, which Yumdrake
runs in their name, and restores. A run whose plan checks failed is `failed` and is listed. `cancelled`, `rejected`,
`expired` and `invalidated` are not failures. A run that succeeded with allowed failures is not one either.

**Polling.** With every Inbox poll: `GET /api/v1/runs` with the three states, `since=7d`, `limit=100`, following
`next_before` to the end. The API has no filter for the requester, so Core filters, and stores nothing of other people's runs. The `id` is asked for with
`GET /api/v1/me` when the token is checked and kept with the connector; without it nothing is listed.

**One item per run.** `external_id` is `SERVER HOST[:PORT]/USER ID/RUN NUMBER`. Only items of the connected server and user are listed, so another
server or account never shows, or takes over the flags of, an earlier one's runs. While the source is off or disconnected, its items are not
listed, because nothing could settle them; they are back when it is on again. An item that a session works on is always listed.
The title is `JOB NAME, ENVIRONMENT`.

**When it goes.** An item is settled, and no longer listed unless a session works on it, when:
- a later deploy run *covers* it and succeeded, whoever started it, or covers it and failed as well (then that one, if the owner's, is listed instead; another person's failure settles nothing). Failed means here `failed` or
  `partially_succeeded`: one that still `needs_reconciliation` may end as cancelled, so it hides nothing yet. A run
  covers an earlier one of the same job and environment when its services include all services that did not succeed in
  the earlier one. A run without services, such as one that failed while it was planned, covers nothing, and only a later success of
  the owner's own in the same job and environment settles it. The same goes for a failed run whose services all
  succeeded: what failed was a step outside them. A `restore` run covers nothing;
- it needed reconciliation and is now `succeeded` or `cancelled`: Core reads such a run by its number when a poll no longer returns it;
- it is older than 7 days, or the owner dismissed it.

Settling is no news: it does not mark the item unseen. Later succeeded runs are read with `state=succeeded`, `since=7d`, only
for the jobs and environments that have an open item. When this query fails, items stay.

**Opening** reads `GET /api/v1/runs/{id}`. Type label "Deploy" or "Restore". Facts: run, environment, versions, started by (web, CLI,
schedule or trigger), started, finished. Section "What failed": for each entry of `summary.failures` the step, service, short reason and detail. No
actions besides opening it in Yumdrake. `comment` is refused with a sentence, and "Finish agent" offers no comment for such an item.

**What an AI may read.** Yumdrake has a data policy per environment label for AI assistants. `GET /api/v1/runs/{id}/handoff`
applies it, `GET /api/v1/runs/{id}` does not. So:
- **The brief** is built from the handoff's `prompt` (at most 60,000 characters), fenced as text from outside like every brief.
- When the handoff cannot be had (404 of an older server, 403 when its feature is off, no answer in 10 s), the brief holds only
  the job, environment, run number, versions, step and service names, states and the link, and says that the details were left out and why.
- The ticket check, the drafted comment and the headless part of `workspace.suggest` are never run on a Yumdrake item.

**The repository.** Yumdrake does not say which repository a service's code is in. The first time, the owner picks it in the
start form. When the agent has started in a worktree, Core remembers the repository for that server and job, and
`workspace.suggest` answers it the next time ("Used last time for this job"). A path that is gone is not suggested.

## Tools for agents

**Yumdrake.** While a token is stored for `yumdrake_agents` and was not `refused`, every new or resumed agent, on this computer and on hosts, gets
`YUMDRAKE_SERVER` and `YUMDRAKE_TOKEN`. A server that is down for a while therefore takes nothing away. Core checks this token every hour, also
with the Inbox source off, and sends the one notice when it is refused, for example because it expired. They win over a sign-in the owner made with `yumdrake login`, for agents only.
- The two are one pair. When the owner stored a credential by hand for either variable, Switchyard adds neither, and the card says so: a token
  never goes to a server it was not given for.
- With a server on `localhost`, agents on hosts get neither: there the address is another computer.
- A token that cannot be read stops no session: the usual `credential_unavailable` notice. It reaches running agents only when they are resumed.
- The environment view names the source "Yumdrake" and never shows the value.
- Without this connector agents get nothing from Switchyard; a sign-in or variable of the owner's own works as in their terminal.

**Opening agents.** `yard new` and `yard list` do this already on Core's computer. Two things are added:
- **From a host.** `docs/remote.md` says that the link is not a second door to Core's API, "because that would let another computer use this one". That stays. Two link methods
  are added, `agents.open` and `agents.list`. Core takes the host from the link: an agent on a host opens and lists agents of that host only.
  An Inbox item, attachments and log bundles cannot be named from there. The agent that asks must be running. One host can have at most 20 agents that are not over
  and open at most 10 in 10 minutes this way. An agent on Core's computer may name any host, as now, without these limits.
- **A notice** to the owner, "NAME opened the agent NAME", so that none appears unexplained.

`yard new` and `yard list` use these methods when `SWITCHYARD_SESSION_ID` is set, and the present ones otherwise, or when Core does not
know the new ones. Without `--host`, the new agent runs where its opener runs. As today, it starts when an app is open.

**What agents are told.** The text for `yard plan` gets two more parts, each on its own condition, delivered the same way
(`--append-system-prompt`, `developer_instructions`, or the end of the first message). Together under 200 words. Settings shows the whole text.

| Part | When | Says |
|---|---|---|
| Other agents | the setting is on, the Runner knows the methods | `yard new --repo PATH --name NAME --prompt TEXT`, `yard list`; the new agent knows only what the prompt says; open one when the user asks for it |
| Yumdrake | the agent gets the two variables and the CLI is found on that computer | that `yumdrake` is signed in; `runs list`, `runs show`, `runs log`, `versions running`, `plan`, `run`, each with `-o json`; `-h` for the rest; read freely, but start, cancel, restore, approve or reject only when the user asks |

This is guidance, not a check. Switchyard limits nothing (design.md, section 8); the token's permissions, approvals and freezes in
Yumdrake do. An agent that reads a log with the CLI is held by the token and not by the data policy, so the card's help says: give
`view_logs` only for environments whose logs an AI may read.

## Contract (all additive)

- `SourceKind` gains `yumdrake`; in `enabled_sources` it means "failed runs in the Inbox".
- `Settings.yumdrake_url` (string, empty), `Settings.teach_open_agents` (bool, true).
- `connectors.*` know `yumdrake` and `yumdrake_agents`. `site` is the server for both and is stored once. Unlike Jira's it keeps
  scheme and port; a path, query and user name are cut. `https` only, except `http` to `localhost` or a loopback address. Another address
  makes both entries `unchecked`, and a saved token is never sent to a new address: `connectors.connect` with a changed `site` needs the token again.
- `ConnectorStatus` gains `access?` (`read_only`, `changes`) and `note?` (a sentence that is no problem, such as the one about the same person).
  `cli_missing?` of `yumdrake_agents` is true when the CLI is not found on this computer. `place` is the server's host. `missing` of `yumdrake` is `view_logs` when a limited token lacks it everywhere.
  It is `incomplete` then, and the Inbox works all the same.
- `agents.open {opener, ...}` with the fields of `CreateSession` answers a `Session`, and `agents.list {opener}` a `Session[]`, so `yard new` and `yard list`
  keep every option and their `--json` output. `opener` is the session that asks. Over a link: -32602 for another host, `source_item_id` or
  `attachments`; -32001 for an `opener` that is not on that host.
- Notice kind `agent_opened`. Capability `yumdrake`; the Runner says in its version whether it relays the two methods, as for `plan.*`.

**Failures**

| What happens | What the owner sees |
|---|---|
| 401 | `refused`: "Yumdrake no longer accepts this token." One notice. |
| 403 on the runs | `refused`, with Yumdrake's own message |
| 429, 5xx, no answer | as for other sources: `unreachable` after the third time; `Retry-After` is kept to |
| An answer that is not Yumdrake's | "This address is not a Yumdrake server." Nothing is saved. |

Redirects to another host are not followed with a token. Unknown run states and new fields are ignored, never an error. Yumdrake's texts are plain text, cut to the limits of other items.

## Where it goes

- `crates/intake`: `yumdrake.rs`, a `Source`, with its checks in `check.rs`.
- `crates/core`: connectors, inbox (settling, the brief), `creds.rs` and `agent_env.rs`, the taught text, `suggest.rs`, `agents.*`.
- `crates/runner`, `crates/yard`: the two relayed methods; finding `yumdrake` as `claude` and `codex` are found.
- `apps/kde`, `apps/gnome`, `apps/macos`: the card, the item's icon and name, the switch, the notice. The rest of an item is drawn from `detail`.
- `docs`: api.md, remote.md, design.md, and a page on making the two tokens.

Order: Core with `yard` and the Runner; then the three apps, which can be built side by side against the contract. One release.

## Tests

- **Recorded answers** (every pull request): only the owner's runs of several people's; paging; each way an item is settled and each it is not (fewer
  services, no services, another environment, a restore, a failed query); another server or account, and the source off; handoff present, 403 and 404, and that the fallback brief holds no error text; no headless call for a Yumdrake item; no token in answers, errors, logs or `Debug`; none sent to a new address.
- **Agents**: the variables on this computer and on a host, new and resumed; never the owner's token; a credential stored by hand for either variable; a refused and an unreachable token; a `localhost` server on a host; the text under each condition.
- **The link**: an agent on host H opens one on H; another host is refused; `sessions.create` is still unknown there.
- **With Yumdrake on Floci** (nightly and by hand, as Yumdrake's own Floci tests are slow and flaky): Yumdrake at a pinned commit; a run that
  really fails is listed; an agent's CLI reads its log; a later success settles it. No AWS account. Not on the Mac runners, which are down.

**Done when** those pass, and the owner has connected their own server and seen one of their failed runs in the Inbox.

## Facts, from Yumdrake's repository on 2026-12-25 (read, not tried)

- `/handoff` was merged on 2026-12-21 (pull request 205). The published CLI 0.1.0 of 2026-12-10 has every command named above, but not `investigate`.
- A person may have 8 event streams open. This design uses none.
- A token lasts 90 days unless told otherwise, 365 at most.
- `yumdrake` is not on the `PATH` of the owner's computer. The version of their server is not known.

## Left to the builder

The words of the two taught parts within the table, the icon, the test server's shape, and how a settled item is stored.
