# Routines and saved connections

Approved by the owner on 2026-12-30. Lines marked "call" are ours and can be changed by the owner.

## Why

The owner wants an agent to start by itself at set times with a set prompt, and to reach servers and databases they chose for it, without being there.

## Today

- **Servers belong to one agent** (`docs/servers.md`). Rows are in `session_servers`, passwords in the key store under `SESSION.SERVER.PART`, and they are deleted when the agent is `done`. There is no list to pick from.
- **Core offers a launch; an app's terminal starts it.** With no app open nothing starts. Closing the window on the Mac keeps the app running; quitting stops its agents.
- A turn that ended without a question leaves the agent `waiting_on_me` (`finished_turn` in `crates/core/src/engine/launcher.rs`). It does not become `done` by itself.
- `try` needs a running agent.
- An agent runs as the owner. The list of servers gives access and is no limit on plain `ssh`.

## Part 1: saved connections

**Settings, Connections:** a list of servers (SSH) and databases, with the form that agents have today, "Try", and accepting a key or certificate. RDP is left out: an agent cannot work with it (call). At most 100.

- The same rules as for an agent's server: names, fields, secrets in the key store, keys accepted by the owner, a refused login held back, database logins that can only read.
- A password stays until the connection is deleted or its password is forgotten. **This is new:** until now none outlived its agent. The page says so.
- "Try" works without an agent: Core starts `yard connect NAME --check` for the book itself.
- An agent's own servers stay as they are. Choosing saved connections for ordinary agents is not in this version.

### How it is stored

- A table `saved_servers (id PRIMARY KEY, position, data)` with the same JSON as `session_servers.data`. **Not** rows in `session_servers` under a made-up session: `servers_sweep` of this and every older version deletes rows of sessions that do not exist.
- Key store entries `saved.ID.PART`, service `switchyard-server`.
- Entries that wait to be deleted are noted in a table of their own, `saved_secret_leftovers`, **not** in `server_secret_leftovers`: an older version would find no session for `saved.*` there and delete a password that is in use.
- `server_entry_delete` and `delete_leftovers` work out the owner from the first part of the entry's name and delete what no row of that owner names. For `saved` they have to look in `saved_servers`, or each save would delete the password it has just written.
- A table `session_grants (session_id, saved_id, PRIMARY KEY (session_id, saved_id))`: what one run's agent may use.
- All three tables are made with `CREATE TABLE IF NOT EXISTS` outside the migrations.

### How an agent reaches one

- The servers of a session are its own rows **and** the saved ones granted to it, read fresh each time. `yard servers`, `yard connect` and `yard query` do not change, and a changed connection is used at once.
- What is learnt in a run (a key that changed, a refused login, the time it worked) is written to the saved row, so the owner puts it right in one place.
- `servers.save`, `remove`, `accept_key` and `try` of a **session** refuse a granted one: "This connection is saved in Settings. Change it there."
- **A session that ends, is removed or is swept never touches a saved row or its secret.** Only its grants go. This is the easiest thing to get wrong here: `servers_secrets_gone`, `end_access`, `servers_forget` and `servers_sweep` must use the session's own rows only.
- A database that goes through a server (`through`) can only be granted together with that server; the picker adds it and says so.
- **The book is closed to agents.** `yard connect --check` for a "Try" speaks to Core as the owner `saved` over the same socket that agents use. So `servers.list`, `secret`, `host_key` and `result` answer for `saved` only while a "Try" that Core started is under way, and only for that connection and the server it goes through. At any other time `saved` is an unknown session.
- Names: an agent's own server and a granted one cannot have the same name. `servers.save` compares with both; renaming a saved connection to the name of an own server of a live agent that has the grant is refused. The limit of 20 counts own rows only.

## Part 2: routines

### What the owner sees

- **A page "Routines"** in the sidebar: each routine with name, on/off, next run, last run with its result, and what it can reach. "Run now", "Edit", "Delete".
- **The form:** name, prompt, schedule, agent, where it works, connections.
- **Its runs:** time, result, link to the agent; the newest 50 are kept.
- An agent started by a routine shows the routine's name. Otherwise it is an ordinary agent.

### Schedule

- `weekly`: one or more weekdays and one or more times (all seven days: daily). `once`: a date and a time. No cron line and no "every N minutes" in this version (call).
- The computer's time zone, read at each look. A time that the change to summer time skips runs at the first minute after the gap; one that comes twice runs the first time only.

### When it runs

Core looks every 20 seconds. A routine is **due** when an occurrence lies after `handled_until` and not after now.

- Due, and no app that can host a terminal is registered: it stays due and says "Waits for Switchyard to open". Nothing is made yet.
- Due, and the previous run is active: recorded as `skipped`, with the reason.
- Due otherwise: `handled_until` becomes now and a run `starting` is stored, **then** the agent is made. The order is: the run's row, `handled_until`, the session. The session carries the run's id (`Session.routine.run_id`), stored in the same write as the session. So several missed occurrences give one run, and a crash never gives two.
- Creating, switching on, or changing the schedule sets `handled_until` to now: nothing in the past runs. A `once` whose time has passed is refused.
- A `once` that ran is switched off and stays in the list.
- "Run now" starts one at once, changes neither schedule nor `handled_until`, works for a routine that is off, and is refused while a run is active.
- At Core's start a run `starting` looks for the session that carries its id and goes on with it. Without one it becomes `failed`: "Switchyard stopped while this run began." An occurrence that already has a run is not started again, also when `handled_until` was not written.

**A run is over** when its session is gone, `done`, `failed` or `review`, or its turn is finished and it asks nothing. An agent that waits for the owner, for an answer, a permission or because it was interrupted in its work, is active. Without this rule every second run would be skipped, since agents stay open after their work.

**`finished_turn` alone does not tell.** It is also true after a restart of Core for an agent that had asked something (questions are in memory only), after a turn that ended with an error, and after a stop at a plan's limit. So a run's state is stored in `routine_runs` at each change. It becomes `finished` only on a `Stop` that Core heard, with no question, no `StopFailure` and no `limit_stop`. After a restart the stored state stands until the agent reports something new. A stop by an error or a limit is `waiting`.

### Where it works

- A repository, each run in a new worktree and branch; an existing folder; or **a folder of its own**, `<scratch root>/routines/<routine id>`, the same for each run. So the CLI's question whether to trust the folder comes once, and notes of earlier runs are there (call). Core makes that folder and starts the agent in it as in an existing folder (`WorkspaceRequest::Folder`), **never** as `Scratch`: discarding a scratch agent deletes its folder. It stays when the routine is deleted, and the question before deleting says where it is.
- This computer or a host. **With connections only this computer** (call): a saved key file and "Try" are of this computer.
- OpenCode is not offered: it has not been looked at for this (call).

### What it may do

The same as any agent. Its CLI's own permissions decide what it asks. Where they do not allow `yard connect` or `yard query`, the run waits for the owner. The form says so once; Switchyard changes no permission.

### Connections of a run

Before the agent is made, each chosen connection is looked at in the book. If one is deleted, has no accepted key or holds back a refused login, **no agent is made**: the run is `needs_you` and names it. "Run now" tries again. One that cannot be reached is found by the agent, which says so and waits, as today. The grants are written before the launch is offered, and are of that run only: a changed choice counts from the next run. When the next run starts, the grants of the earlier runs go: their agents stay open, without access (call). The form says so. Until then the last run's agent keeps its access, so that the owner can go on with it.

### Results

`starting`, `running`, `waiting` (for the owner), `finished`, `failed`, `skipped`, `needs_you`; worked out from the session where there is one. With `finished` the first 300 characters of the agent's last message.

### Agents and routines

- `yard routine list`, `yard routine connections` (names and kinds only, `routines.connections`), `yard routine add`, `yard routine change ID`. Agents of this computer only.
- **What an agent sends is a proposal.** It does nothing until the owner presses Approve in the app, which shows prompt, schedule, place and connections. A change leaves the approved version running as it was. The reason: a changed prompt would run with the access the owner gave to the old one, and text that an agent reads could make it write one.
- The owner gets a notice for each proposal. At most 20 are open; the next is refused.
- `routines.save`, `enable`, `delete`, `run_now`, `approve`, `reject` and **every** `saved_servers.*` call, `list` and `try` too, refuse an agent's process (`not_an_agent`).
- Who proposes is worked out from the calling process (`asker`), never from a parameter.
- Every agent is told in a sentence that it can propose a routine when the owner asks for one.

**What this does not protect.** An agent runs as the owner. It can use plain `ssh` with the owner's keys, and a process that hides whose child it is can ask Core as an app does. `docs/servers.md` says so today and has to say it for routines. "Cannot reach what was not selected" holds for `yard`, not for the computer. Do not promise more in any text.

## Contract (additive, capabilities `saved_servers` and `routines`)

```
saved_servers.list {} | save {server, secret?, forget_secret?} | remove {id}
             | accept_key {id, fingerprint} | try {id}          -> Servers
event saved_servers_changed {}

routines.list {} -> Routine[]                routines.save {routine: RoutineInput} -> Routine
routines.delete {id} -> {}                   routines.enable {id, on} -> Routine
routines.run_now {id} -> Routine             routines.runs {id} -> RoutineRun[]
routines.propose {id?, routine: RoutineInput} -> Routine
routines.approve {id, at} | routines.reject {id, at} -> Routine or {}
routines.connections {} -> [{id, name, kind}]          (for `yard`)
event routines_changed {}

RoutineInput {id?, name, prompt, schedule, agent?, host?, workspace, connections: saved id[], remote_control?}
workspace    {kind: "worktree", repo_path, base_branch?} | {kind: "folder", path} | {kind: "own"}
schedule     {kind: "weekly", days: ["mon", ...], times: ["09:00", ...]} | {kind: "once", at: "2027-01-04T09:00"}
Routine      {...RoutineInput, id, enabled, approved, next_run?, waits_for_app, last_run?: RoutineRun,
              proposal?: {by, at, routine: RoutineInput}}
RoutineRun   {id, routine_id, at, by_hand, state, reason?, session_id?, said?}

Session.routine?: {id, name, run_id}
```

- Removing a saved connection that routines use is allowed after a question that names them; their next run is `needs_you`. Removing one that a saved database goes through is refused, as today.
- `approve` and `reject` refuse when the proposal is not the one that was shown: `at` is that of the proposal.
- `sessions.create` gets **no** field for connections: an agent could then grant itself some.
- Routines are in `routines.json`, written as `templates.json` is (whole or not at all, 0600, unknown fields kept, a broken file set aside and never overwritten). Runs are in a table `routine_runs (id PRIMARY KEY, routine_id, at, data)`.

## Approaches

1. **Core keeps time and saved connections are a book of their own (chosen by the owner).** A login is typed once, and a change reaches every routine.
2. A list of servers for each routine: smaller, but a login is typed again for each.
3. The system's timers (launchd, systemd) that call `yard new`: two implementations, no missed-run rule, and no place for connections.

## Not goals

Runs in the cloud; runs with no app open; kinds of routines; chains of routines; finishing or removing a routine's agents by itself; saved connections for ordinary agents; cron lines; choosing a model (no agent start in Switchyard has that today, so the CLI's own default counts); attachments and log bundles for a routine.
